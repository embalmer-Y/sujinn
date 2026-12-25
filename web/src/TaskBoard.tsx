import type { Task, TaskDetail } from './api'

export type TaskAction = 'pause' | 'resume' | 'cancel'

interface TaskBoardProps {
  tasks: Task[]
  details: Record<string, TaskDetail>
  botNames: Record<string, string>
  expanded: string | null
  activity: Record<string, string>
  error: string | null
  busyTask: string | null
  onToggle: (taskId: string) => void
  onAction: (action: TaskAction, taskId: string) => void
  onRefresh: () => void
}

const TASK_STATUS: Record<string, string> = {
  draft: '待确认',
  active: '进行中',
  paused: '已暂停',
  awaiting_merge: '待合并',
  done: '已完成',
  failed: '失败',
  cancelled: '已取消',
}

const SUBTASK_STATUS: Record<string, string> = {
  pending: '等待依赖',
  ready: '待派发',
  running: '运行中',
  awaiting_review: '待验收',
  done: '已通过',
  failed: '失败',
  interrupted: '已中断',
  cancelled: '已取消',
}

function badge(value: string, labels: Record<string, string>) {
  return labels[value] ?? value
}

/** 任务看板：每个任务一张卡，展开看 spec、子任务和运行中的 worker 文本。 */
export default function TaskBoard({
  tasks,
  details,
  botNames,
  expanded,
  activity,
  error,
  busyTask,
  onToggle,
  onAction,
  onRefresh,
}: TaskBoardProps) {
  return (
    <section className="task-board">
      <div className="task-board-head">
        <span className="muted small">共 {tasks.length} 个任务</span>
        <button className="small-button" onClick={onRefresh}>
          刷新
        </button>
      </div>
      {error && <div className="error">{error}</div>}
      {tasks.length === 0 && (
        <p className="muted small">
          还没有任务。让主 Bot 开始干活后，这里会出现任务卡。
        </p>
      )}
      {tasks.map((task) => {
        const detail = details[task.id]
        const open = expanded === task.id
        const total = detail?.subtasks.length ?? 0
        const done = detail?.subtasks.filter((subtask) => subtask.status === 'done').length ?? 0
        const busy = busyTask === task.id
        return (
          <article key={task.id} className={`task-card status-${task.status}`}>
            <button className="task-head" onClick={() => onToggle(task.id)}>
              <span className="task-title">{task.title}</span>
              <span className={`badge ${task.status}`}>{badge(task.status, TASK_STATUS)}</span>
            </button>
            <div className="task-meta muted small">
              {task.complexity ?? '未定级'} · {task.cwd}
            </div>
            {detail && total > 0 && (
              <div className="task-progress" title={`${done}/${total} 个子任务已通过`}>
                <span style={{ width: `${Math.round((done / total) * 100)}%` }} />
              </div>
            )}
            {detail && (
              <div className="task-count muted small">
                子任务 {done}/{total} 已通过
              </div>
            )}
            <div className="task-actions">
              {task.status === 'active' && (
                <button className="small-button" disabled={busy} onClick={() => onAction('pause', task.id)}>
                  暂停
                </button>
              )}
              {task.status === 'paused' && (
                <button className="small-button" disabled={busy} onClick={() => onAction('resume', task.id)}>
                  继续
                </button>
              )}
              {(task.status === 'active' || task.status === 'paused' || task.status === 'failed') && (
                <button
                  className="small-button danger"
                  disabled={busy}
                  onClick={() => onAction('cancel', task.id)}
                >
                  取消
                </button>
              )}
            </div>
            {open && (
              <div className="task-detail">
                {!detail && <p className="muted small">加载中…</p>}
                {detail && (
                  <>
                    <p className="task-goal">{detail.task.goal}</p>
                    {detail.task.spec && (
                      <details className="task-spec">
                        <summary>任务规格</summary>
                        <pre>{detail.task.spec}</pre>
                      </details>
                    )}
                    {detail.subtasks.length === 0 && (
                      <p className="muted small">还没有子任务。</p>
                    )}
                    {detail.subtasks.map((subtask) => {
                      const live = subtask.status === 'running' ? activity[subtask.id] : undefined
                      return (
                        <div key={subtask.id} className={`subtask status-${subtask.status}`}>
                          <div className="subtask-head">
                            <span className="subtask-idx">{subtask.idx + 1}</span>
                            <span className="subtask-title">{subtask.title}</span>
                            <span className={`badge ${subtask.status}`}>
                              {badge(subtask.status, SUBTASK_STATUS)}
                            </span>
                          </div>
                          <div className="muted small">
                            {subtask.kind === 'write' ? '可写' : '只读'} · Bot{' '}
                            {botNames[subtask.bot_id] ?? subtask.bot_id.slice(0, 8)}
                            {subtask.depends_on.length > 0 && ` · 依赖 ${subtask.depends_on.length} 个`}
                          </div>
                          <div className="subtask-desc">{subtask.description}</div>
                          <div className="muted small">验收：{subtask.acceptance}</div>
                          {live && <pre className="activity">{live}</pre>}
                          {subtask.note && <div className="subtask-note">要求：{subtask.note}</div>}
                          {subtask.last_error && (
                            <div className="subtask-error">错误：{subtask.last_error}</div>
                          )}
                          {subtask.result && (
                            <details>
                              <summary>结果</summary>
                              <pre>{subtask.result}</pre>
                            </details>
                          )}
                        </div>
                      )
                    })}
                  </>
                )}
              </div>
            )}
          </article>
        )
      })}
    </section>
  )
}
