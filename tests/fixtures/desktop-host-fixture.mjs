// A stand-in for the desktop host process (docs/contracts/desktop-host-v1.md), driven by tests/desktop-host.test.ts.
// argv: <mode> --too-desktop-host <pipe> <nonce>. Modes: normal, silent (stops answering pings), wrong-nonce.
import { connect } from 'node:net'
const [mode] = process.argv.slice(2), index = process.argv.indexOf('--too-desktop-host')
const pipe = process.argv[index + 1], nonce = process.argv[index + 2]
const socket = connect(pipe)
const send = message => socket.write(JSON.stringify(message) + '\n')
let buffer = '', silent = mode === 'silent', next = 0
socket.setEncoding('utf8')
socket.on('connect', () => send({ t: 'hello', nonce: mode === 'wrong-nonce' ? '0'.repeat(64) : nonce, pid: process.pid }))
socket.on('close', () => process.exit(0))
socket.on('error', () => process.exit(0))
socket.on('data', chunk => {
  buffer += chunk
  for (let end = buffer.indexOf('\n'); end >= 0; end = buffer.indexOf('\n')) {
    const message = JSON.parse(buffer.slice(0, end)); buffer = buffer.slice(end + 1)
    if (message.t === 'ping') { if (!silent) send({ t: 'pong' }); continue }
    if (message.t === 'quit') process.exit(0)
    if (message.t === 'create') send({ t: 'created', id: message.id, hwnd: 4242 + message.id - 1_000_000 })
    if (message.t === 'load') {
      send({ t: 'result', rid: message.rid, ok: true })
      // The page asks the main process something and reports media, as a renderer would.
      send({ t: 'invoke', rid: `h${++next}`, id: message.id, channel: 'too:request', args: [{ type: 'ping' }] })
      send({ t: 'emit', id: message.id, channel: 'too:media', args: [{ type: 'ready' }] })
      send({ t: 'resolve', rid: `h${++next}`, url: 'too-asset://media/x' })
    }
    if (message.t === 'send') send({ t: 'log', level: 'info', message: 'send', details: { id: message.id, channel: message.channel, args: message.args } })
    if (message.t === 'reply') send({ t: 'log', level: 'info', message: 'reply', details: { rid: message.rid, value: message.value } })
    if (message.t === 'call' && message.method === 'executeJavaScript') send({ t: 'result', rid: message.rid, ok: true, value: `ran:${message.args[0]}` })
    if (message.t === 'call' && message.method === 'crash') process.exit(3)
    if (message.t === 'call' && message.method === 'hang') silent = true
  }
})
