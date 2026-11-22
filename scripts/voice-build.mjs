// Publish the local voice engine (native/voice-engine). Needs a .NET SDK (9 or later); set DOTNET to its dotnet.exe
// when it is not on PATH.
//   x64:   framework-dependent, runs on the .NET 9 runtime shipped in resources/dotnet (passed as DOTNET_ROOT).
//   arm64 (--arch=arm64): self-contained — the ARM64 package ships an x64 .NET (for Lively under emulation), and the
//          engine should run natively.
import { spawnSync } from 'node:child_process'
import { existsSync, rmSync } from 'node:fs'
import { resolve } from 'node:path'
import { windowsTarget } from './windows-target.mjs'
const root = resolve(import.meta.dirname, '..')
const { arch } = windowsTarget()
const rid = `win-${arch}`, selfContained = arch === 'arm64'
const dotnet = process.env.DOTNET || 'dotnet'
const out = resolve(root, 'native/voice-engine/bin/publish', rid)
// Start clean: a previous publish of the other kind would leave its runtime files behind.
rmSync(out, { recursive: true, force: true })
const result = spawnSync(dotnet, ['publish', resolve(root, 'native/voice-engine/TooVoice.csproj'), '-c', 'Release', '-r', rid, '--self-contained', String(selfContained), '-o', out, '-v', 'q', '--nologo'], { stdio: 'inherit', env: { ...process.env, DOTNET_CLI_TELEMETRY_OPTOUT: '1', DOTNET_NOLOGO: '1' } })
if (result.status !== 0) throw Error('voice engine build failed')
if (!existsSync(resolve(out, 'too-voice.exe'))) throw Error('too-voice.exe missing after publish')
console.log('voice engine ->', out)
