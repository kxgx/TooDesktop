import { it, expect } from 'vitest'
import { mkdtemp, mkdir, writeFile, rm } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { dotnetRuntimeEnvironment, inspectDotnetDesktopRuntime } from '../packages/integrations/dotnet-runtime.ts'
import { LIVELY_STARTUP_TIMEOUT_MS } from '../packages/integrations/lively-process.ts'

async function createFile(path: string) {
  await mkdir(dirname(path), { recursive: true })
  await writeFile(path, '')
}

it('requires the host, base runtime and Windows desktop runtime together', async () => {
  const root = await mkdtemp(join(tmpdir(), 'too-dotnet-'))
  try {
    await createFile(join(root, 'shared/Microsoft.WindowsDesktop.App/9.0.19/PresentationFramework.dll'))
    expect(inspectDotnetDesktopRuntime(root)).toMatchObject({ ready: false, desktopVersion: '9.0.19', missing: ['hostfxr', 'Microsoft.NETCore.App 9'] })
    await createFile(join(root, 'host/fxr/9.0.19/hostfxr.dll'))
    await createFile(join(root, 'shared/Microsoft.NETCore.App/9.0.19/coreclr.dll'))
    expect(inspectDotnetDesktopRuntime(root)).toMatchObject({ ready: true, hostVersion: '9.0.19', coreVersion: '9.0.19', desktopVersion: '9.0.19', missing: [] })
  } finally { await rm(root, { recursive: true, force: true }) }
})

it('pins Lively apphost lookup to the bundled runtime and keeps the original timeout', () => {
  const root = resolve('portable-runtime')
  const environment = dotnetRuntimeEnvironment(root)
  expect(environment.DOTNET_ROOT).toBe(root)
  expect(environment.DOTNET_ROOT_X64).toBe(root)
  expect(environment.DOTNET_MULTILEVEL_LOOKUP).toBe('0')
  expect(LIVELY_STARTUP_TIMEOUT_MS).toBe(12000)
})
