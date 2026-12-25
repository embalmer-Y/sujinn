// sujinn 浏览器聊天页的 RPC 客户端。
//
// 协议与服务端/命令行相同：WebSocket 上的 JSON 帧，第一帧是 hello。

export const PROTOCOL_VERSION = 1
export const MIN_SERVER_VERSION = 1

export interface HelloOk {
  protocol: number
  min_client: number
  server: { name: string; version: string }
  capabilities: string[]
  principal: string
  device?: { id: string; label?: string }
  last_event_id: number
}

export interface ServerEvent {
  id: number
  ts: number
  k: string
  d: any
  task_id?: string
  subtask_id?: string
}

export interface Task {
  id: string
  title: string
  goal: string
  spec?: string
  complexity?: string
  status: string
  cwd: string
  project_id?: string
  branch?: string
  worktree_path?: string
  base_ref?: string
  base_commit?: string
  base_branch?: string
  merged_at?: number
  merge_error?: string
  branch_deleted_at?: number
  created_at: number
  updated_at: number
}

export interface Project {
  id: string
  name: string
  path: string
  kind: string
  repo_root?: string
  base_ref?: string
  shared_dirs: string[]
  copy_files: string[]
  created_at: number
  updated_at: number
}

export interface DiffFile {
  path: string
  additions: number
  deletions: number
  binary: boolean
}

export interface CommitInfo {
  hash: string
  author: string
  date: string
  subject: string
}

export interface TaskDiffResult {
  task_id: string
  branch?: string
  base_ref?: string
  base_commit?: string
  head?: string
  worktree_path?: string
  diff_stat: string
  files: DiffFile[]
  commits: CommitInfo[]
}

export interface Bot {
  id: string
  name: string
  role: string
  prompt: string
  backend: string
  permission: string
  status: string
}

export interface Subtask {
  id: string
  task_id: string
  idx: number
  title: string
  description: string
  acceptance: string
  bot_id: string
  kind: string
  depends_on: string[]
  status: string
  result?: string
  note?: string
  last_error?: string
  created_at: number
  updated_at: number
}

export interface TaskDetail {
  task: Task
  subtasks: Subtask[]
}

export interface Approval {
  id: string
  kind: string
  status: string
  title: string
  detail?: string
  task_id?: string
  subtask_id?: string
  payload: any
  created_at: number
  resolved_at?: number
  resolved_by?: string
  decision?: string
  reason?: string
}

export interface RpcErrorShape {
  code: string
  message: string
  data?: any
}

export class RpcError extends Error {
  code: string
  data: any

  constructor(error: RpcErrorShape) {
    super(`${error.code}: ${error.message}`)
    this.code = error.code
    this.data = error.data ?? null
  }
}

type Pending = {
  resolve: (value: any) => void
  reject: (error: Error) => void
}

type Frame = { t: string; [key: string]: any }

/** 连接信息：服务端地址和它签发的设备令牌。 */
export interface Connection {
  endpoint: string
  token: string
}

const CONNECTION_KEY = 'sujinn.connection'

export function loadConnection(): Connection | null {
  try {
    const raw = localStorage.getItem(CONNECTION_KEY)
    if (!raw) return null
    const parsed = JSON.parse(raw) as Connection
    if (typeof parsed.endpoint !== 'string' || typeof parsed.token !== 'string') return null
    return parsed
  } catch {
    return null
  }
}

export function saveConnection(connection: Connection): void {
  localStorage.setItem(CONNECTION_KEY, JSON.stringify(connection))
}

export function clearConnection(): void {
  localStorage.removeItem(CONNECTION_KEY)
}

/** 一个 48–128 位小写十六进制的设备令牌（32 字节随机数）。 */
export function randomDeviceToken(): string {
  const bytes = new Uint8Array(32)
  crypto.getRandomValues(bytes)
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('')
}

/**
 * 解析配对链接：
 * - 命令行链接 `sujinn://pair?endpoint=<ws-url>&ticket=<ticket>`
 * - 浏览器链接 `http://host:port/#pair=<编码后的命令行链接>`
 */
export function parsePairingLink(input: string): { endpoint: string; ticket: string } | null {
  let pairingUrl = input.trim()
  if (!pairingUrl) return null
  if (pairingUrl.startsWith('http://') || pairingUrl.startsWith('https://')) {
    const marker = '#pair='
    const index = pairingUrl.indexOf(marker)
    if (index < 0) return null
    pairingUrl = pairingUrl.slice(index + marker.length)
  }
  let decoded: string
  try {
    decoded = decodeURIComponent(pairingUrl)
  } catch {
    decoded = pairingUrl
  }
  const prefix = 'sujinn://pair?'
  if (!decoded.startsWith(prefix)) return null
  const params = new URLSearchParams(decoded.slice(prefix.length))
  const endpoint = params.get('endpoint')
  const ticket = params.get('ticket')
  if (!endpoint || !ticket) return null
  if (!endpoint.startsWith('ws://') && !endpoint.startsWith('wss://')) return null
  return { endpoint, ticket }
}

export class Client {
  hello!: HelloOk
  onEvent: (event: ServerEvent) => void = () => {}
  onResync: (from: number, reason: string) => void = () => {}
  onClose: () => void = () => {}

  private ws: WebSocket
  private pending = new Map<number, Pending>()
  private nextId = 1
  private closed = false

  private constructor(ws: WebSocket) {
    this.ws = ws
  }

  static connect(endpoint: string, token: string | null): Promise<Client> {
    return new Promise((resolve, reject) => {
      let ws: WebSocket
      try {
        ws = new WebSocket(endpoint)
      } catch (error) {
        reject(error instanceof Error ? error : new Error(String(error)))
        return
      }
      const client = new Client(ws)
      let settled = false

      const timer = window.setTimeout(() => {
        if (settled) return
        settled = true
        ws.close()
        reject(new Error('连接或握手超时'))
      }, 10000)

      ws.onopen = () => {
        ws.send(
          JSON.stringify({
            t: 'hello',
            protocol: PROTOCOL_VERSION,
            min_server: MIN_SERVER_VERSION,
            client: { name: 'sujinn-web', version: '0.1.0' },
            capabilities: [],
            token,
          }),
        )
      }

      ws.onerror = () => {
        if (settled) return
        settled = true
        window.clearTimeout(timer)
        reject(new Error(`无法连接 ${endpoint}`))
      }

      ws.onclose = (event) => {
        if (!settled) {
          settled = true
          window.clearTimeout(timer)
          reject(new Error(`连接被关闭（${event.code}）`))
          return
        }
        client.closed = true
        for (const waiter of client.pending.values()) {
          waiter.reject(new Error('连接已断开'))
        }
        client.pending.clear()
        client.onClose()
      }

      ws.onmessage = (message) => {
        let frame: Frame
        try {
          frame = JSON.parse(String(message.data)) as Frame
        } catch {
          return
        }
        if (!settled) {
          settled = true
          window.clearTimeout(timer)
          if (frame.t === 'hello.ok') {
            client.hello = frame as unknown as HelloOk
            ws.onmessage = (later) => client.receive(later)
            resolve(client)
          } else if (frame.t === 'res' && frame.ok === false) {
            reject(new RpcError(frame.e as RpcErrorShape))
            ws.close()
          } else {
            reject(new Error('握手失败：服务端返回了意外的帧'))
            ws.close()
          }
          return
        }
        client.receive(message)
      }
    })
  }

  private receive(message: MessageEvent): void {
    let frame: Frame
    try {
      frame = JSON.parse(String(message.data)) as Frame
    } catch {
      return
    }
    switch (frame.t) {
      case 'res': {
        const waiter = this.pending.get(frame.id)
        if (!waiter) return
        this.pending.delete(frame.id)
        if (frame.ok) waiter.resolve(frame.r ?? null)
        else waiter.reject(new RpcError(frame.e as RpcErrorShape))
        return
      }
      case 'ev':
        this.onEvent(frame as unknown as ServerEvent)
        return
      case 'resync':
        this.onResync(Number(frame.from ?? 0), String(frame.reason ?? ''))
        return
      case 'ping':
        this.send({ t: 'pong', ts: frame.ts })
        return
      default:
        return
    }
  }

  private send(frame: Frame): void {
    if (this.closed || this.ws.readyState !== WebSocket.OPEN) return
    this.ws.send(JSON.stringify(frame))
  }

  /** 发一个请求并等响应。 */
  request(method: string, params: unknown = null, timeoutMs = 30000): Promise<any> {
    const id = this.nextId++
    return new Promise((resolve, reject) => {
      if (this.closed) {
        reject(new Error('连接已断开'))
        return
      }
      const timer = window.setTimeout(() => {
        if (this.pending.delete(id)) reject(new Error(`${method} 超时`))
      }, timeoutMs)
      this.pending.set(id, {
        resolve: (value) => {
          window.clearTimeout(timer)
          resolve(value)
        },
        reject: (error) => {
          window.clearTimeout(timer)
          reject(error)
        },
      })
      this.send({ t: 'req', id, m: method, p: params })
    })
  }

  close(): void {
    this.closed = true
    this.ws.close()
  }
}

/** 用配对票据换设备令牌，并用设备令牌完成一次登录（这一步让票据作废）。 */
export async function pairWithTicket(ticket: string, endpoint: string): Promise<Connection> {
  const ticketClient = await Client.connect(endpoint, ticket)
  try {
    const deviceToken = randomDeviceToken()
    await ticketClient.request('pairing.exchangeTicket', {
      ticket,
      device_token: deviceToken,
      label: 'browser',
    })
    const connection: Connection = { endpoint, token: deviceToken }
    saveConnection(connection)
    return connection
  } finally {
    ticketClient.close()
  }
}
