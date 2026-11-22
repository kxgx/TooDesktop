import { existsSync, readdirSync } from 'node:fs'
import { join, resolve } from 'node:path'

export type DotnetRuntimeInspection = {
  root: string
  ready: boolean
  hostVersion?: string
  coreVersion?: string
  desktopVersion?: string
  missing: string[]
}

function versions(root: string, relative: string, requiredFile: string) {
  const directory = join(root, relative)
  if (!existsSync(directory)) return []
  return readdirSync(directory, { withFileTypes: true })
    .filter(entry => entry.isDirectory() && /^9\.0\.\d+$/.test(entry.name) && existsSync(join(directory, entry.name, requiredFile)))
    .map(entry => entry.name)
    .sort((a, b) => b.localeCompare(a, undefined, { numeric: true }))
}

export function inspectDotnetDesktopRuntime(root: string): DotnetRuntimeInspection {
  const normalized = resolve(root)
  const host = versions(normalized, 'host/fxr', 'hostfxr.dll')
  const core = versions(normalized, 'shared/Microsoft.NETCore.App', 'coreclr.dll')
  const desktop = versions(normalized, 'shared/Microsoft.WindowsDesktop.App', 'PresentationFramework.dll')
  const missing = [
    !host.length && 'hostfxr',
    !core.length && 'Microsoft.NETCore.App 9',
    !desktop.length && 'Microsoft.WindowsDesktop.App 9'
  ].filter((value): value is string => Boolean(value))
  return { root: normalized, ready: missing.length === 0, hostVersion: host[0], coreVersion: core[0], desktopVersion: desktop[0], missing }
}

export function dotnetRuntimeEnvironment(root: string): NodeJS.ProcessEnv {
  const normalized = resolve(root)
  return {
    ...process.env,
    DOTNET_ROOT: normalized,
    DOTNET_ROOT_X64: normalized,
    DOTNET_MULTILEVEL_LOOKUP: '0',
    DOTNET_NOLOGO: '1',
    DOTNET_CLI_TELEMETRY_OPTOUT: '1'
  }
}
