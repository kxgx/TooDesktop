import { lstat, mkdir, readFile, realpath, rename, symlink, unlink, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { AppError } from '../core/store.ts'

const ownerFile = 'too-desktop-owner.json'
const leaseFile = 'too-desktop-profile-lease.json'
export const backgroundSettings = { SysTrayIcon: false, Startup: false, IsFirstRun: false }
type Settings = Record<string, unknown>
const samePath = (a: string, b: string) => resolve(a).toLowerCase() === resolve(b).toLowerCase()
async function readJson(path: string): Promise<Settings | null> {
  try {
    const value: unknown = JSON.parse((await readFile(path, 'utf8')).replace(/^\uFEFF/, ''))
    if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('配置不是对象')
    return value as Settings
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return null
    throw new AppError('backend_unavailable', `无法读取壁纸引擎配置：${String(error)}`)
  }
}

async function sameRealPath(a: string, b: string) {
  try { return samePath(await realpath(a), await realpath(b)) } catch { return false }
}

async function entry(path: string) {
  return lstat(path).catch(error => {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return null
    throw error
  })
}

function processAlive(pid: unknown) {
  if (typeof pid !== 'number' || !Number.isInteger(pid) || pid <= 0) return false
  try { process.kill(pid, 0); return true } catch { return false }
}

function validLease(lease: Settings | null, system: string, held: string) {
  return lease?.product === 'too-desktop' && typeof lease.systemDirectory === 'string' && typeof lease.heldDirectory === 'string'
    && samePath(lease.systemDirectory, system) && samePath(lease.heldDirectory, held)
}

async function saveLease(path: string, system: string, held: string, target: string) {
  const temporary = `${path}.${randomUUID()}.tmp`
  await writeFile(temporary, JSON.stringify({ product: 'too-desktop', systemDirectory: system, heldDirectory: held, targetDirectory: target, ownerPid: process.pid, at: new Date().toISOString() }, null, 2))
  await rename(temporary, path)
}

/**
 * A portable TooDesktop that was force-closed (crash, power loss, task kill) leaves the Lively entry pointing at its
 * own folder; when that copy is then deleted or moved the entry points nowhere and every TooDesktop fails with
 * "mkdir ... ENOENT". Remove such a dead link (it has nothing behind it) and put back the profile it set aside.
 * Returns what was done, for the log.
 */
export async function repairLivelyEntry(systemDirectory: string) {
  const system = resolve(systemDirectory), held = `${system}.too-desktop-held`, done: string[] = []
  const current = await entry(system)
  if (current?.isSymbolicLink() && await realpath(system).then(() => false, () => true)) { await unlink(system); done.push('removed-dead-link') }
  const heldEntry = await entry(held)
  if (!await entry(system) && heldEntry?.isDirectory() && !heldEntry.isSymbolicLink()) { await rename(held, system); done.push('restored-held-profile') }
  return done
}

export type PortableLivelyProfile = { profileDir: string; heldStandalone: boolean; release(): Promise<void> }

export async function mountPortableLivelyProfile(systemDirectory: string, portableDirectory: string): Promise<PortableLivelyProfile> {
  const target = resolve(portableDirectory), system = resolve(systemDirectory), held = `${system}.too-desktop-held`
  await mkdir(target, { recursive: true })
  let current = await entry(system), heldEntry = await entry(held)
  const leasePath = join(target, leaseFile)

  if (current?.isSymbolicLink() && !await sameRealPath(system, target)) {
    const previousTarget = await realpath(system).catch(() => null)
    const previousOwner = previousTarget ? await readJson(join(previousTarget, ownerFile)) : null
    const previousLeasePath = previousTarget ? join(previousTarget, leaseFile) : ''
    const previousLease = previousLeasePath ? await readJson(previousLeasePath) : null
    const previousOwned = previousOwner?.product === 'too-desktop' || previousLease?.product === 'too-desktop'
    if (!previousTarget || !previousOwned) throw new AppError('backend_conflict', 'Lively 数据入口不属于 TooDesktop，未修改现有数据')
    if (processAlive(previousLease?.ownerPid) && previousLease?.ownerPid !== process.pid) throw new AppError('backend_conflict', '另一份 TooDesktop 正在使用壁纸引擎，请先退出它')
    if (heldEntry && !validLease(previousLease, system, held)) throw new AppError('backend_conflict', '旧 TooDesktop 的配置恢复记录不完整，未修改现有数据')
    await unlink(system)
    if (heldEntry) await rename(held, system)
    await unlink(previousLeasePath).catch(() => {})
    current = await entry(system)
    heldEntry = await entry(held)
  }

  const lease = await readJson(leasePath), leaseValid = validLease(lease, system, held)
  if (lease && !leaseValid) throw new AppError('backend_conflict', 'Lively 配置交换记录无效，未修改现有数据')
  if (processAlive(lease?.ownerPid) && lease?.ownerPid !== process.pid) throw new AppError('backend_conflict', '另一份 TooDesktop 正在使用壁纸引擎，请先退出它')

  let holdsStandalone = false
  if (current && !current.isSymbolicLink()) {
    if (!current.isDirectory()) throw new AppError('backend_conflict', 'Lively 配置入口不是目录，未修改现有数据')
    if (heldEntry) throw new AppError('backend_conflict', '检测到尚未恢复的 Lively 配置，未修改现有数据')
    await saveLease(leasePath, system, held, target)
    await rename(system, held)
    try { await symlink(target, system, 'junction'); holdsStandalone = true }
    catch (error) {
      await rename(held, system).catch(() => {})
      await unlink(leasePath).catch(() => {})
      throw error
    }
  } else if (current) {
    if (!await sameRealPath(system, target)) throw new AppError('backend_conflict', 'Lively 数据入口属于另一处 TooDesktop，未接管')
    if (heldEntry && !leaseValid) throw new AppError('backend_conflict', '发现来源不明的 Lively 保留目录，未修改现有数据')
    holdsStandalone = Boolean(heldEntry)
    await saveLease(leasePath, system, held, target)
  } else {
    if (heldEntry && !leaseValid) throw new AppError('backend_conflict', '发现来源不明的 Lively 保留目录，未修改现有数据')
    holdsStandalone = Boolean(heldEntry)
    await saveLease(leasePath, system, held, target)
    try { await symlink(target, system, 'junction') }
    catch (error) { await unlink(leasePath).catch(() => {}); throw error }
  }

  let released = false
  return {
    profileDir: system,
    heldStandalone: holdsStandalone,
    async release() {
      if (released) return
      released = true
      const actual = await lstat(system).catch(() => null)
      if (actual?.isSymbolicLink() && await sameRealPath(system, target)) await unlink(system)
      else if (actual) throw new AppError('backend_conflict', 'Lively 数据入口已变化，未覆盖现有数据')
      if (holdsStandalone) {
        const saved = await lstat(held).catch(() => null)
        if (!saved?.isDirectory() || saved.isSymbolicLink()) throw new AppError('backend_conflict', '原有 Lively 配置不完整，保留目录未删除')
        await rename(held, system)
      }
      await unlink(leasePath).catch(() => {})
    }
  }
}

// Stock Lively has one per-user profile. Existing profiles need an explicit,
// verified development migration, never silent adoption of another installation.
export async function claimLivelyProfile(directory: string, executable: string, adopt = false, portable = false) {
  const marker = join(directory, ownerFile), owner = await readJson(marker)
  if (owner) {
    if (owner.product !== 'too-desktop' || typeof owner.executable !== 'string')
      throw new AppError('backend_conflict', '壁纸引擎配置属于另一处安装，未修改其设置')
    if (!samePath(owner.executable, executable)) {
      const previousExists = await lstat(owner.executable).then(value => value.isFile()).catch(() => false)
      if (!portable || previousExists) throw new AppError('backend_conflict', '壁纸引擎配置属于另一处安装，未修改其设置')
      const temporary = `${marker}.${randomUUID()}.tmp`
      await writeFile(temporary, JSON.stringify({ ...owner, executable: resolve(executable), movedAt: new Date().toISOString() }, null, 2))
      await rename(temporary, marker)
    }
    return
  }
  if (!adopt && await readJson(join(directory, 'Settings.json')))
    throw new AppError('backend_conflict', '检测到已有 Lively 配置，无法自动接管；请在引擎配置中处理安装冲突')
  await mkdir(directory, { recursive: true })
  await writeFile(marker, JSON.stringify({ product: 'too-desktop', executable: resolve(executable), adopted: adopt, at: new Date().toISOString() }, null, 2), { flag: 'wx' })
}

export async function inspectLivelyProfile(directory: string, executable: string, portable = false) {
  await claimLivelyProfile(directory, executable, false, portable)
  const settings = await readJson(join(directory, 'Settings.json'))
  return { needsUpdate: Object.entries(backgroundSettings).some(([key, value]) => settings?.[key] !== value) }
}

// Call only after the owned engine exits; Lively saves settings during shutdown.
export async function configureLivelyProfile(directory: string, executable: string, portable = false) {
  await claimLivelyProfile(directory, executable, false, portable)
  const path = join(directory, 'Settings.json'), original = await readJson(path)
  if (original && Object.entries(backgroundSettings).every(([key, value]) => original[key] === value)) return
  if (original) {
    try { await writeFile(join(directory, 'too-desktop-settings-backup.json'), await readFile(path), { flag: 'wx' }) }
    catch (error) { if ((error as NodeJS.ErrnoException).code !== 'EEXIST') throw error }
  }
  const temporary = join(directory, `Settings.${randomUUID()}.tmp`)
  await writeFile(temporary, JSON.stringify({ ...original, ...backgroundSettings }, null, 2))
  await rename(temporary, path)
}
