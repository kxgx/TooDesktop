import { it, expect } from 'vitest'
import { lstat, mkdtemp, mkdir, readFile, realpath, symlink, writeFile, rm } from 'node:fs/promises'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { claimLivelyProfile, configureLivelyProfile, inspectLivelyProfile, mountPortableLivelyProfile } from '../packages/integrations/lively-profile.ts'

it('leaves an existing unowned profile unchanged and reports the conflict', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'too-lively-'))
  try {
    const before = JSON.stringify({ SysTrayIcon: true, Startup: true, WallpaperDir: 'personal-library' })
    await writeFile(join(dir, 'Settings.json'), before)
    await expect(configureLivelyProfile(dir, join(dir, 'Lively.exe'))).rejects.toMatchObject({ code: 'backend_conflict' })
    expect(await readFile(join(dir, 'Settings.json'), 'utf8')).toBe(before)
  } finally { await rm(dir, { recursive: true, force: true }) }
})

it('migrates an explicitly owned profile, preserves unrelated settings and keeps its original backup', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'too-lively-')), exe = join(dir, 'Lively.exe')
  try {
    const original = { SysTrayIcon: true, Startup: true, IsFirstRun: true, WallpaperDir: 'kept-library', VideoPlayer: 5, FutureSetting: { enabled: true } }
    await writeFile(join(dir, 'Settings.json'), JSON.stringify(original))
    await claimLivelyProfile(dir, exe, true)
    await configureLivelyProfile(dir, exe)
    const result = JSON.parse(await readFile(join(dir, 'Settings.json'), 'utf8'))
    expect(result).toEqual({ ...original, SysTrayIcon: false, Startup: false, IsFirstRun: false })
    await configureLivelyProfile(dir, exe)
    expect(JSON.parse(await readFile(join(dir, 'too-desktop-settings-backup.json'), 'utf8'))).toEqual(original)
    expect((await inspectLivelyProfile(dir, exe)).needsUpdate).toBe(false)
    await expect(configureLivelyProfile(dir, join(dir, 'other', 'Lively.exe'))).rejects.toMatchObject({ code: 'backend_conflict' })
  } finally { await rm(dir, { recursive: true, force: true }) }
})

it('sets background preferences before first launch, and refuses to overwrite corrupt settings', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'too-lively-')), exe = join(dir, 'Lively.exe')
  try {
    await configureLivelyProfile(dir, exe)
    expect(JSON.parse(await readFile(join(dir, 'Settings.json'), 'utf8'))).toEqual({ SysTrayIcon: false, Startup: false, IsFirstRun: false })
    await writeFile(join(dir, 'Settings.json'), 'broken')
    await expect(configureLivelyProfile(dir, exe)).rejects.toMatchObject({ code: 'backend_unavailable' })
    expect(await readFile(join(dir, 'Settings.json'), 'utf8')).toBe('broken')
  } finally { await rm(dir, { recursive: true, force: true }) }
})

it('keeps the Lively profile inside the portable data directory and removes only its junction on release', async () => {
  const root = await mkdtemp(join(tmpdir(), 'too-lively-portable-')), system = join(root, 'local-app-data', 'Lively Wallpaper'), portable = join(root, 'TooDesktop', 'data', 'lively')
  try {
    await mkdir(join(root, 'local-app-data'), { recursive: true })
    const mounted = await mountPortableLivelyProfile(system, portable)
    expect((await lstat(system)).isSymbolicLink()).toBe(true)
    await writeFile(join(mounted.profileDir, 'Settings.json'), '{"portable":true}')
    expect(await readFile(join(portable, 'Settings.json'), 'utf8')).toBe('{"portable":true}')
    await mounted.release()
    await expect(lstat(system)).rejects.toMatchObject({ code: 'ENOENT' })
    expect(await readFile(join(portable, 'Settings.json'), 'utf8')).toBe('{"portable":true}')
  } finally { await rm(root, { recursive: true, force: true }) }
})

it('temporarily holds an existing standalone Lively profile and restores it unchanged', async () => {
  const root = await mkdtemp(join(tmpdir(), 'too-lively-portable-conflict-')), system = join(root, 'Lively Wallpaper'), portable = join(root, 'portable')
  try {
    await mkdir(system)
    await writeFile(join(system, 'Settings.json'), '{"standalone":true}')
    const mounted = await mountPortableLivelyProfile(system, portable)
    expect((await lstat(system)).isSymbolicLink()).toBe(true)
    expect(await readFile(`${system}.too-desktop-held/Settings.json`, 'utf8')).toBe('{"standalone":true}')
    await writeFile(join(mounted.profileDir, 'Settings.json'), '{"portable":true}')
    await mounted.release()
    expect((await lstat(system)).isDirectory()).toBe(true)
    expect(await readFile(join(system, 'Settings.json'), 'utf8')).toBe('{"standalone":true}')
    expect(await readFile(join(portable, 'Settings.json'), 'utf8')).toBe('{"portable":true}')
    await expect(lstat(`${system}.too-desktop-held`)).rejects.toMatchObject({ code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

it('recovers a portable profile swap left by an interrupted previous run', async () => {
  const root = await mkdtemp(join(tmpdir(), 'too-lively-portable-recover-')), system = join(root, 'Lively Wallpaper'), portable = join(root, 'portable')
  try {
    await mkdir(system)
    await writeFile(join(system, 'Settings.json'), '{"standalone":true}')
    await mountPortableLivelyProfile(system, portable)
    const recovered = await mountPortableLivelyProfile(system, portable)
    await recovered.release()
    expect(await readFile(join(system, 'Settings.json'), 'utf8')).toBe('{"standalone":true}')
  } finally { await rm(root, { recursive: true, force: true }) }
})

it('replaces a stale junction from another stopped TooDesktop copy', async () => {
  const root = await mkdtemp(join(tmpdir(), 'too-lively-portable-stale-')), system = join(root, 'Lively Wallpaper'), previous = join(root, 'old-copy', 'data', 'lively'), current = join(root, 'new-copy', 'data', 'lively')
  try {
    await mkdir(previous, { recursive: true })
    await claimLivelyProfile(previous, join(root, 'old-copy', 'Lively.exe'))
    await symlink(previous, system, 'junction')
    const mounted = await mountPortableLivelyProfile(system, current)
    expect((await realpath(system)).toLowerCase()).toBe((await realpath(current)).toLowerCase())
    expect(await readFile(join(previous, 'too-desktop-owner.json'), 'utf8')).toContain('too-desktop')
    await mounted.release()
    await expect(lstat(system)).rejects.toMatchObject({ code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

it('updates a portable owner marker after the whole application directory was moved', async () => {
  const root = await mkdtemp(join(tmpdir(), 'too-lively-portable-move-')), profile = join(root, 'data', 'lively'), previous = join(root, 'old-location', 'Lively.exe'), current = join(root, 'new-location', 'Lively.exe')
  try {
    await claimLivelyProfile(profile, previous)
    await claimLivelyProfile(profile, current, false, true)
    expect(JSON.parse(await readFile(join(profile, 'too-desktop-owner.json'), 'utf8'))).toMatchObject({ product: 'too-desktop', executable: current })
  } finally { await rm(root, { recursive: true, force: true }) }
})
