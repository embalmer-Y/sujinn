import { useCallback, useEffect, useRef, useState } from 'react'
import {
  Client,
  clearConnection,
  loadConnection,
  pairWithTicket,
  parsePairingLink,
  type Approval,
  type Bot,
  type Connection,
  type Project,
  type ServerEvent,
  type Subtask,
  type Task,
  type TaskDiffResult,
  type TaskDetail,
} from './api'
import TaskBoard, { type TaskAction } from './TaskBoard'

interface Message {
  id: number
  role: string
  content: string
  ts?: number
}

interface ToolEntry {
  callId: string
  tool: string
  status: string
  input?: string
  result?: string
}

function appendMessage(messages: Message[], message: Message): Message[] {
  if (messages.some((existing) => existing.id === message.id)) return messages
  return [...messages, message]
}

function upsertTask(tasks: Task[], task: Task): Task[] {
  const index = tasks.findIndex((item) => item.id === task.id)
  if (index < 0) return [task, ...tasks]
  const next = [...tasks]
  next[index] = task
  return next
}

function mergeSubtask(subtasks: Subtask[], subtask: Subtask): Subtask[] {
  const index = subtasks.findIndex((item) => item.id === subtask.id)
  const next = [...subtasks]
  if (index < 0) next.push(subtask)
  else next[index] = subtask
  next.sort((left, right) => left.idx - right.idx)
  return next
}

async function exchangeLink(input: string): Promise<Connection> {
  const target = parsePairingLink(input)
  if (!target) throw new Error('不是有效的配对链接')
  return pairWithTicket(target.ticket, target.endpoint)
}

export default function App() {
  const [messages, setMessages] = useState<Message[]>([])
  const [stream, setStream] = useState('')
  const [thinking, setThinking] = useState('')
  const [tools, setTools] = useState<ToolEntry[]>([])
  const [error, setError] = useState<string | null>(null)
  const [connected, setConnected] = useState(false)
  const [principal, setPrincipal] = useState('')
  const [serverLabel, setServerLabel] = useState('')
  const [needsSetup, setNeedsSetup] = useState(false)
  const [linkInput, setLinkInput] = useState('')
  const [setupError, setSetupError] = useState<string | null>(null)
  const [pairing, setPairing] = useState(false)
  const [input, setInput] = useState('')
  const [sending, setSending] = useState(false)
  const [view, setView] = useState<'chat' | 'tasks'>('chat')
  const [tasks, setTasks] = useState<Task[]>([])
  const [botNames, setBotNames] = useState<Record<string, string>>({})
  const [projectNames, setProjectNames] = useState<Record<string, string>>({})
  const [details, setDetails] = useState<Record<string, TaskDetail>>({})
  const [expanded, setExpanded] = useState<string | null>(null)
  const [activity, setActivity] = useState<Record<string, string>>({})
  const [diffs, setDiffs] = useState<Record<string, TaskDiffResult>>({})
  const [diffBusy, setDiffBusy] = useState<string | null>(null)
  const [diffError, setDiffError] = useState<{ taskId: string; message: string } | null>(null)
  const [busyTask, setBusyTask] = useState<string | null>(null)
  const [taskError, setTaskError] = useState<string | null>(null)
  const [approvals, setApprovals] = useState<Approval[]>([])
  const [approvalBusy, setApprovalBusy] = useState<string | null>(null)
  const [approvalError, setApprovalError] = useState<string | null>(null)

  const clientRef = useRef<Client | null>(null)
  const connectionRef = useRef<Connection | null>(null)
  const lastEventRef = useRef<number | null>(null)
  const reconnectTimer = useRef<number | null>(null)
  const bottomRef = useRef<HTMLDivElement | null>(null)
  const attachRef = useRef<(connection: Connection) => Promise<void>>(async () => {})
  const detailsRef = useRef<Record<string, TaskDetail>>(details)
  const expandedRef = useRef<string | null>(expanded)
  detailsRef.current = details
  expandedRef.current = expanded

  const loadDetail = useCallback(async (taskId: string) => {
    const client = clientRef.current
    if (!client) return
    try {
      const detail = (await client.request('tasks.get', { task_id: taskId })) as TaskDetail
      setDetails((current) => ({ ...current, [detail.task.id]: detail }))
      setTasks((current) => upsertTask(current, detail.task))
      setTaskError(null)
    } catch (detailError: any) {
      setTaskError(String(detailError?.message ?? detailError))
    }
  }, [])

  const refreshTasks = useCallback(async () => {
    const client = clientRef.current
    if (!client) return
    try {
      const result = await client.request('tasks.list')
      setTasks((result.tasks ?? []) as Task[])
      const open = expandedRef.current
      if (open) void loadDetail(open)
    } catch (tasksError: any) {
      setTaskError(String(tasksError?.message ?? tasksError))
    }
  }, [loadDetail])

  const refreshBots = useCallback(async () => {
    const client = clientRef.current
    if (!client) return
    try {
      const result = await client.request('bots.list')
      const names: Record<string, string> = {}
      for (const bot of (result.bots ?? []) as Bot[]) names[bot.id] = bot.name
      setBotNames(names)
    } catch {
      /* 任务看板里的 Bot 名字只是辅助信息；取不到就用 id 前缀 */
    }
  }, [])

  const refreshProjects = useCallback(async () => {
    const client = clientRef.current
    if (!client) return
    try {
      const result = await client.request('projects.list')
      const names: Record<string, string> = {}
      for (const project of (result.projects ?? []) as Project[]) names[project.id] = project.name
      setProjectNames(names)
    } catch {
      /* 项目名只是辅助信息；取不到就不显示 */
    }
  }, [])

  const loadDiff = useCallback(async (taskId: string) => {
    const client = clientRef.current
    if (!client) return
    setDiffBusy(taskId)
    setDiffError(null)
    try {
      const diff = (await client.request('tasks.diff', { task_id: taskId })) as TaskDiffResult
      setDiffs((current) => ({ ...current, [taskId]: diff }))
    } catch (diffFailure: any) {
      setDiffError({ taskId, message: String(diffFailure?.message ?? diffFailure) })
    } finally {
      setDiffBusy((current) => (current === taskId ? null : current))
    }
  }, [])

  const refreshApprovals = useCallback(async () => {
    const client = clientRef.current
    if (!client) return
    try {
      const result = await client.request('approvals.list', { status: 'pending', limit: 50 })
      setApprovals((result.approvals ?? []) as Approval[])
    } catch {
      /* 审批列表取不到不影响聊天 */
    }
  }, [])

  const handleEvent = useCallback((event: ServerEvent) => {
    lastEventRef.current = event.id
    const data = event.d ?? {}
    switch (event.k) {
      case 'chat.user_message':
        if (data.message) setMessages((current) => appendMessage(current, data.message as Message))
        return
      case 'chat.lead_message':
        if (data.message) setMessages((current) => appendMessage(current, data.message as Message))
        setStream('')
        return
      case 'lead.turn_start':
        setStream('')
        setThinking('')
        setTools([])
        setError(null)
        return
      case 'lead.text':
        setStream((current) => current + String(data.text ?? ''))
        return
      case 'lead.thinking':
        setThinking((current) => current + String(data.text ?? ''))
        return
      case 'lead.tool_call':
        setTools((current) => [
          ...current,
          {
            callId: String(data.call_id ?? ''),
            tool: String(data.tool ?? 'tool'),
            status: 'running',
            input: JSON.stringify(data.input ?? null).slice(0, 400),
          },
        ])
        return
      case 'lead.tool_result':
        setTools((current) => {
          const index = current.findIndex((entry) => entry.callId === data.call_id)
          if (index < 0) return current
          const next = [...current]
          next[index] = {
            ...next[index],
            status: String(data.status ?? 'done'),
            result: String(data.result ?? '').slice(0, 400),
          }
          return next
        })
        return
      case 'lead.turn_end':
        if (data.ok === false) setError(String(data.error ?? '主 Bot 这一轮失败了'))
        setStream('')
        return
      case 'bot.created':
      case 'bot.updated': {
        const bot = data.bot as Bot | undefined
        if (!bot) return
        setBotNames((current) => ({ ...current, [bot.id]: bot.name }))
        return
      }
      case 'task.created':
      case 'task.updated': {
        const task = data.task as Task | undefined
        if (!task) return
        setTasks((current) => upsertTask(current, task))
        setDiffs((current) => {
          if (!(task.id in current)) return current
          const next = { ...current }
          delete next[task.id]
          return next
        })
        setDiffError((current) => (current?.taskId === task.id ? null : current))
        if (expandedRef.current === task.id) void loadDetail(task.id)
        return
      }
      case 'subtask.updated': {
        const subtask = data.subtask as Subtask | undefined
        if (!subtask) return
        setDetails((current) => {
          const detail = current[subtask.task_id]
          if (!detail) return current
          return {
            ...current,
            [subtask.task_id]: {
              ...detail,
              subtasks: mergeSubtask(detail.subtasks, subtask),
            },
          }
        })
        if (subtask.status === 'running') {
          setActivity((current) => {
            if (!(subtask.id in current)) return current
            const next = { ...current }
            delete next[subtask.id]
            return next
          })
        }
        return
      }
      case 'worker.text': {
        const id = event.subtask_id
        if (!id) return
        const text = String(data.text ?? '')
        setActivity((current) => ({
          ...current,
          [id]: ((current[id] ?? '') + text).slice(-300),
        }))
        return
      }
      case 'worker.tool_call': {
        const id = event.subtask_id
        if (!id) return
        setActivity((current) => ({
          ...current,
          [id]: `工具：${String(data.tool ?? 'tool')}`,
        }))
        return
      }
      case 'worker.interrupted': {
        const id = event.subtask_id
        if (!id) return
        setActivity((current) => ({ ...current, [id]: '已中断' }))
        return
      }
      case 'approval.created':
      case 'approval.resolved':
        void refreshApprovals()
        return
      default:
        return
    }
  }, [loadDetail, refreshApprovals])

  const subscribe = useCallback(async (client: Client, since: number | null) => {
    try {
      await client.request('events.subscribe', since === null ? {} : { since })
    } catch (subscribeError: any) {
      if (subscribeError?.code === 'resync_required') {
        // 游标比日志新或缺口太大：重新拉历史，再只接收新事件。
        const history = await client.request('chat.history', { limit: 500 })
        setMessages(history.messages ?? [])
        lastEventRef.current = null
        const since = subscribeError?.data?.last_event_id
        await client.request('events.subscribe', typeof since === 'number' ? { since } : {})
        return
      }
      throw subscribeError
    }
  }, [])

  const attach = useCallback(
    async (connection: Connection) => {
      const client = await Client.connect(connection.endpoint, connection.token)
      clientRef.current = client
      connectionRef.current = connection
      setPrincipal(client.hello.principal)
      setServerLabel(`${client.hello.server.name} ${client.hello.server.version}`)
      setConnected(true)
      setNeedsSetup(false)

      client.onEvent = handleEvent
      client.onResync = (_from, _reason) => {
        void (async () => {
          try {
            const history = await client.request('chat.history', { limit: 500 })
            setMessages(history.messages ?? [])
            lastEventRef.current = null
            await client.request('events.subscribe', {})
            void refreshTasks()
            void refreshBots()
            void refreshProjects()
            void refreshApprovals()
            const open = expandedRef.current
            if (open) void loadDetail(open)
          } catch {
            /* 连接断开时由重连处理 */
          }
        })()
      }
      client.onClose = () => {
        setConnected(false)
        scheduleReconnect(connection)
      }

      const history = await client.request('chat.history', { limit: 200 })
      setMessages(history.messages ?? [])
      await subscribe(client, lastEventRef.current ?? client.hello.last_event_id)
      void refreshTasks()
      void refreshBots()
      void refreshProjects()
      void refreshApprovals()
      const open = expandedRef.current
      if (open) void loadDetail(open)
    },
    [handleEvent, subscribe, refreshTasks, refreshBots, refreshProjects, refreshApprovals, loadDetail],
  )

  useEffect(() => {
    const pairIndex = window.location.hash.indexOf('#pair=')
    if (pairIndex >= 0) {
      const link = window.location.href
      setLinkInput(link)
      setPairing(true)
      void exchangeLink(link)
        .then((connection) => {
          window.history.replaceState(null, '', window.location.pathname + window.location.search)
          return attach(connection)
        })
        .catch((pairError: any) => {
          setSetupError(String(pairError?.message ?? pairError))
          setNeedsSetup(true)
        })
        .finally(() => setPairing(false))
      return
    }
    const saved = loadConnection()
    if (saved) {
      void attach(saved).catch((attachError: any) => {
        setSetupError(String(attachError?.message ?? attachError))
        setNeedsSetup(true)
      })
    } else {
      setNeedsSetup(true)
    }
    // 只在首次挂载时执行。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  function scheduleReconnect(connection: Connection) {
    if (reconnectTimer.current !== null) window.clearTimeout(reconnectTimer.current)
    reconnectTimer.current = window.setTimeout(() => {
      void attachRef.current(connection).catch(() => {
        // 服务端还没回来：继续重试。
        scheduleReconnect(connection)
      })
    }, 2000)
  }

  attachRef.current = attach

  useEffect(() => {
    if (view !== 'tasks') return
    void refreshTasks()
    void refreshBots()
    void refreshProjects()
    void refreshApprovals()
    const open = expandedRef.current
    if (open) void loadDetail(open)
  }, [view, refreshTasks, refreshBots, refreshProjects, refreshApprovals, loadDetail])

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ block: 'end' })
  }, [messages, stream, error, tools])

  async function submitLink() {
    setPairing(true)
    setSetupError(null)
    try {
      const connection = await exchangeLink(linkInput)
      await attach(connection)
    } catch (linkError: any) {
      setSetupError(String(linkError?.message ?? linkError))
    } finally {
      setPairing(false)
    }
  }

  async function send() {
    const text = input.trim()
    const client = clientRef.current
    if (!text || !client) return
    setInput('')
    setSending(true)
    try {
      await client.request('chat.send', { text })
    } catch (sendError: any) {
      setError(String(sendError?.message ?? sendError))
      setInput(text)
    } finally {
      setSending(false)
    }
  }

  function toggleTask(taskId: string) {
    setTaskError(null)
    if (expanded === taskId) {
      setExpanded(null)
      return
    }
    setExpanded(taskId)
    void loadDetail(taskId)
  }

  async function taskAction(action: TaskAction, taskId: string) {
    const client = clientRef.current
    if (!client || busyTask) return
    setBusyTask(taskId)
    setTaskError(null)
    try {
      const method =
        action === 'pause' ? 'tasks.pause' : action === 'resume' ? 'tasks.resume' : 'tasks.cancel'
      const detail = (await client.request(method, { task_id: taskId })) as TaskDetail
      setDetails((current) => ({ ...current, [detail.task.id]: detail }))
      setTasks((current) => upsertTask(current, detail.task))
    } catch (actionError: any) {
      setTaskError(String(actionError?.message ?? actionError))
    } finally {
      setBusyTask(null)
    }
  }

  async function resolveApproval(approvalId: string, approved: boolean) {
    const client = clientRef.current
    if (!client || approvalBusy) return
    setApprovalBusy(approvalId)
    setApprovalError(null)
    try {
      await client.request('approvals.resolve', { approval_id: approvalId, approved })
      await refreshApprovals()
      void refreshTasks()
    } catch (resolveError: any) {
      setApprovalError(String(resolveError?.message ?? resolveError))
    } finally {
      setApprovalBusy(null)
    }
  }

  function unpair() {
    const client = clientRef.current
    clientRef.current = null
    connectionRef.current = null
    client?.close()
    clearConnection()
    setMessages([])
    setStream('')
    setThinking('')
    setTools([])
    setError(null)
    setTasks([])
    setBotNames({})
    setProjectNames({})
    setDetails({})
    setExpanded(null)
    setActivity({})
    setDiffs({})
    setDiffBusy(null)
    setDiffError(null)
    setTaskError(null)
    setApprovals([])
    setApprovalError(null)
    setView('chat')
    setConnected(false)
    setNeedsSetup(true)
  }

  if (needsSetup) {
    return (
      <div className="app setup">
        <h1>sujinn</h1>
        <p className="muted">
          在服务端运行 <code>sujinnd pair</code> 生成配对链接，把它粘贴到这里。
        </p>
        <textarea
          value={linkInput}
          onChange={(event) => setLinkInput(event.target.value)}
          placeholder="sujinn://pair?endpoint=ws://…&ticket=…  或  http://host:port/#pair=…"
          rows={4}
        />
        {setupError && <div className="error">{setupError}</div>}
        <button onClick={() => void submitLink()} disabled={pairing || !linkInput.trim()}>
          {pairing ? '配对中…' : '配对并连接'}
        </button>
      </div>
    )
  }

  return (
    <div className="app">
      <header>
        <div>
          <span className="title">sujinn</span>
          <span className="muted small"> {serverLabel}</span>
        </div>
        <div className="status">
          <span className={connected ? 'dot ok' : 'dot bad'} />
          <span className="muted small">
            {connected ? `已连接（${principal}）` : '重连中…'}
          </span>
          <button className="link" onClick={unpair}>
            解除
          </button>
        </div>
        <nav className="views">
          <button
            className={view === 'chat' ? 'tab active' : 'tab'}
            onClick={() => setView('chat')}
          >
            聊天
          </button>
          <button
            className={view === 'tasks' ? 'tab active' : 'tab'}
            onClick={() => setView('tasks')}
          >
            任务{tasks.length > 0 ? `（${tasks.length}）` : ''}
          </button>
        </nav>
      </header>

      <main>
        {(approvals.length > 0 || approvalError) && (
          <section className="approval-panel">
            <div className="approval-title">待你确认（{approvals.length}）</div>
            {approvals.map((approval) => (
              <div key={approval.id} className="approval-card">
                <div>
                  <strong>{approval.title}</strong>
                  <span className="muted small"> · {approval.kind}</span>
                </div>
                {approval.detail && <pre>{approval.detail}</pre>}
                <div className="approval-actions">
                  <button
                    className="small-button"
                    disabled={approvalBusy === approval.id}
                    onClick={() => void resolveApproval(approval.id, true)}
                  >
                    批准
                  </button>
                  <button
                    className="small-button danger"
                    disabled={approvalBusy === approval.id}
                    onClick={() => void resolveApproval(approval.id, false)}
                  >
                    拒绝
                  </button>
                </div>
              </div>
            ))}
            {approvalError && <div className="error">{approvalError}</div>}
          </section>
        )}
        {view === 'chat' ? (
          <>
        {messages.map((message) => (
          <div key={message.id} className={`bubble ${message.role}`}>
            <div className="role">{message.role === 'user' ? '你' : '主 Bot'}</div>
            <div className="content">{message.content}</div>
          </div>
        ))}
        {tools.length > 0 && (
          <details className="panel">
            <summary>工具调用（{tools.length}）</summary>
            {tools.map((tool) => (
              <div key={tool.callId} className="tool">
                <div>
                  <strong>{tool.tool}</strong> <span className="muted">{tool.status}</span>
                </div>
                {tool.input && <pre>{tool.input}</pre>}
                {tool.result && <pre>{tool.result}</pre>}
              </div>
            ))}
          </details>
        )}
        {thinking && (
          <details className="panel">
            <summary>思考过程</summary>
            <pre>{thinking}</pre>
          </details>
        )}
        {stream && (
          <div className="bubble lead">
            <div className="role">主 Bot</div>
            <div className="content">{stream}</div>
          </div>
        )}
        {error && <div className="error">{error}</div>}
        <div ref={bottomRef} />
          </>
        ) : (
          <TaskBoard
            tasks={tasks}
            details={details}
            botNames={botNames}
            projectNames={projectNames}
            expanded={expanded}
            activity={activity}
            diffs={diffs}
            diffBusy={diffBusy}
            diffError={diffError}
            error={taskError}
            busyTask={busyTask}
            onToggle={toggleTask}
            onAction={(action, taskId) => void taskAction(action, taskId)}
            onLoadDiff={(taskId) => void loadDiff(taskId)}
            onRefresh={() => void refreshTasks()}
          />
        )}
      </main>

      {view === 'chat' && (
      <footer>
        <textarea
          value={input}
          onChange={(event) => setInput(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && !event.shiftKey) {
              event.preventDefault()
              void send()
            }
          }}
          placeholder="和主 Bot 说点什么…（Enter 发送，Shift+Enter 换行）"
          rows={2}
          disabled={!connected}
        />
        <button onClick={() => void send()} disabled={!connected || sending || !input.trim()}>
          发送
        </button>
      </footer>
      )}
    </div>
  )
}
