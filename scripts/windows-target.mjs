export function windowsTarget(args = process.argv.slice(2)) {
  const arch = args.find(a => a.startsWith('--arch='))?.slice(7) || 'x64'
  if (!['x64', 'arm64'].includes(arch)) throw Error('Unsupported Windows architecture: ' + arch)
  return { arch, nativeTriple: arch === 'arm64' ? 'aarch64-pc-windows-gnullvm' : 'x86_64-pc-windows-gnullvm', nodeDirectory: arch === 'arm64' ? '.runtime/node-arm64' : '.runtime/node', agentDirectory: arch === 'arm64' ? '.data/build/agent-arm64' : '.data/build/agent', appDirectory: '.data/build/app-' + arch }
}

export { windowsPEArchitecture as peArchitecture } from '../packages/update/windows-pe.ts'
