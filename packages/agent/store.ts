import { DatabaseSync } from 'node:sqlite'
import { mkdirSync, copyFileSync } from 'node:fs'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import type { AssistantSession, AssistantTask, AssistantStep, AssistantFile, AssistantQuestion } from '../contracts/assistant.ts'
import type { AssistantWorkspaceInfo } from '../contracts/workspaces.ts'

/** Metadata and tool receipts only. Pi owns the single persisted conversation transcript. */
export class AgentStore {
  private db: DatabaseSync
  constructor(root: string) {
    mkdirSync(root, { recursive: true })
    this.db = new DatabaseSync(join(root, 'assistant.sqlite'))
    this.db.exec(`PRAGMA journal_mode=WAL;
      CREATE TABLE IF NOT EXISTS meta(version INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS sessions(id TEXT PRIMARY KEY,title TEXT NOT NULL,updated_at TEXT NOT NULL,archived INTEGER NOT NULL DEFAULT 0);
      CREATE TABLE IF NOT EXISTS tasks(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,request_id TEXT UNIQUE NOT NULL,data TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS steps(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,task_id TEXT NOT NULL,args TEXT NOT NULL,data TEXT NOT NULL);`)
    const version = this.db.prepare('SELECT version FROM meta').get() as { version: number } | undefined
    if (version && ![1, 2, 3].includes(version.version)) throw new Error('助手数据来自较新版本，请更新应用')
    if (version?.version === 1) { this.db.exec('PRAGMA wal_checkpoint(FULL)'); copyFileSync(join(root, 'assistant.sqlite'), join(root, 'assistant-before-v2.sqlite')) }
    if (version && version.version < 3) { this.db.exec('PRAGMA wal_checkpoint(FULL)'); copyFileSync(join(root, 'assistant.sqlite'), join(root, 'assistant-before-v3.sqlite')) }
    const hasWorkspace = (this.db.prepare('PRAGMA table_info(sessions)').all() as { name: string }[]).some(row => row.name === 'workspace_id')
    this.db.exec(`BEGIN;
      ${hasWorkspace ? '' : 'ALTER TABLE sessions ADD COLUMN workspace_id TEXT;'}
      CREATE TABLE IF NOT EXISTS workspaces(id TEXT PRIMARY KEY, data TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS files(id TEXT NOT NULL, session_id TEXT NOT NULL, data TEXT NOT NULL, PRIMARY KEY(id,session_id));
      CREATE TABLE IF NOT EXISTS questions(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, data TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS controls(id TEXT PRIMARY KEY, data TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS queue(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, data TEXT NOT NULL, paused INTEGER NOT NULL DEFAULT 0, position INTEGER NOT NULL);
      DELETE FROM meta; INSERT INTO meta VALUES (3); COMMIT;`)
    this.db.exec('UPDATE queue SET paused=1')
    for (const task of this.tasks()) if (!settled(task.phase)) this.saveTask({ ...task, phase: 'interrupted', stage: '上次运行中断；已完成的操作不会自动重放', updatedAt: new Date().toISOString() })
    for (const row of this.db.prepare('SELECT data FROM steps').all() as { data: string }[]) {
      const step = JSON.parse(row.data) as AssistantStep
      if (step.state === 'running') this.saveStep({ ...step, state: 'unknown', result: { text: '上次操作未取得回执，请核对桌面状态；不会自动重试' } })
    }
  }
  close() { this.db.close() }
  hasPendingQuestions() { return (this.db.prepare('SELECT data FROM questions').all() as { data: string }[]).some(row => (JSON.parse(row.data) as AssistantQuestion).state === 'pending') }
  sessions(archived = false) { return this.db.prepare('SELECT id,title,updated_at AS updatedAt,workspace_id AS workspaceId FROM sessions WHERE archived=? ORDER BY updated_at DESC LIMIT 200').all(Number(archived)) as AssistantSession[] }
  session(id: string) { const row = this.db.prepare('SELECT id,title,updated_at AS updatedAt,workspace_id AS workspaceId FROM sessions WHERE id=? AND archived=0').get(id) as AssistantSession | undefined; if (!row) throw new Error('会话不存在或已归档'); return row }
  create(workspaceId?: string): AssistantSession { if (workspaceId) this.workspace(workspaceId); const session = { id: randomUUID(), title: '新会话', updatedAt: new Date().toISOString(), workspaceId }; this.db.prepare('INSERT INTO sessions(id,title,updated_at,workspace_id) VALUES (?,?,?,?)').run(session.id, session.title, session.updatedAt, workspaceId || null); return session }
  assign(id: string, workspaceId: string | null) { this.session(id); if (workspaceId) this.workspace(workspaceId); this.db.prepare('UPDATE sessions SET workspace_id=? WHERE id=?').run(workspaceId, id) }
  restore(id: string) { this.db.prepare('UPDATE sessions SET archived=0 WHERE id=?').run(id) }
  workspaces() { return (this.db.prepare('SELECT data FROM workspaces ORDER BY rowid').all() as { data: string }[]).map(row => JSON.parse(row.data) as AssistantWorkspaceInfo) }
  workspace(id: string) { const item = this.workspaces().find(item => item.id === id); if (!item || item.archived) throw new Error('工作区不存在或已归档'); return item }
  saveWorkspace(item: AssistantWorkspaceInfo) { this.db.prepare('INSERT INTO workspaces VALUES (?,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data').run(item.id, JSON.stringify(item)) }
  rename(id: string, title: string) { this.session(id); this.db.prepare('UPDATE sessions SET title=?,updated_at=? WHERE id=?').run(title, new Date().toISOString(), id) }
  archive(id: string) { this.session(id); this.db.prepare('UPDATE sessions SET archived=1 WHERE id=?').run(id) }
  clearSession(id:string){
    this.session(id);this.db.exec('BEGIN IMMEDIATE')
    try{
      for(const table of ['steps','tasks','files','questions','queue'])this.db.prepare(`DELETE FROM ${table} WHERE session_id=?`).run(id)
      for(const row of this.db.prepare('SELECT id,data FROM controls').all() as {id:string;data:string}[])if(JSON.parse(row.data).sessionId===id)this.db.prepare('DELETE FROM controls WHERE id=?').run(row.id)
      this.db.prepare('DELETE FROM sessions WHERE id=?').run(id);this.db.exec('COMMIT')
    }catch(error){this.db.exec('ROLLBACK');throw error}
  }
  tasks() { return (this.db.prepare('SELECT data FROM tasks ORDER BY rowid DESC LIMIT 200').all() as { data: string }[]).map(row => JSON.parse(row.data) as AssistantTask) }
  taskForRequest(id: string) { const row = this.db.prepare('SELECT data FROM tasks WHERE request_id=?').get(id) as { data: string } | undefined; return row && JSON.parse(row.data) as AssistantTask }
  task(id: string) { const row = this.db.prepare('SELECT data FROM tasks WHERE id=?').get(id) as { data: string } | undefined; return row && JSON.parse(row.data) as AssistantTask }
  createTask(task: AssistantTask, requestId: string) { this.db.prepare('INSERT INTO tasks VALUES (?,?,?,?)').run(task.id, task.sessionId, requestId, JSON.stringify(task)); this.db.prepare('UPDATE sessions SET updated_at=? WHERE id=?').run(task.updatedAt, task.sessionId) }
  saveTask(task: AssistantTask) { this.db.prepare('UPDATE tasks SET data=? WHERE id=?').run(JSON.stringify(task), task.id) }
  steps(sessionId: string) { return (this.db.prepare('SELECT data FROM steps WHERE session_id=? ORDER BY rowid').all(sessionId) as { data: string }[]).map(row => JSON.parse(row.data) as AssistantStep) }
  step(id: string) { const row = this.db.prepare('SELECT data,args FROM steps WHERE id=?').get(id) as { data: string; args: string } | undefined; return row && { step: JSON.parse(row.data) as AssistantStep, args: row.args } }
  createStep(step: AssistantStep, args: string) { this.db.prepare('INSERT INTO steps VALUES (?,?,?,?,?)').run(step.id, step.sessionId, step.taskId, args, JSON.stringify(step)) }
  saveStep(step: AssistantStep) { this.db.prepare('UPDATE steps SET data=? WHERE id=?').run(JSON.stringify(step), step.id) }
  files(sessionId: string) { return (this.db.prepare('SELECT data FROM files WHERE session_id=? ORDER BY rowid').all(sessionId) as { data: string }[]).map(row => JSON.parse(row.data) as AssistantFile) }
  addFile(file: AssistantFile) { this.db.prepare('INSERT INTO files VALUES (?,?,?)').run(file.id, file.sessionId, JSON.stringify(file)) }
  questions(sessionId: string) { return (this.db.prepare('SELECT data FROM questions WHERE session_id=? ORDER BY rowid').all(sessionId) as { data: string }[]).map(row => JSON.parse(row.data) as AssistantQuestion) }
  saveQuestion(question: AssistantQuestion) { this.db.prepare('INSERT INTO questions VALUES (?,?,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data').run(question.id, question.sessionId, JSON.stringify(question)) }
  control(id: string) { const row = this.db.prepare('SELECT data FROM controls WHERE id=?').get(id) as { data: string } | undefined; return row ? JSON.parse(row.data) as { sessionId: string; taskId: string; requestKey: string; accepted: boolean } : undefined }
  saveControl(id: string, data: { sessionId: string; taskId: string; requestKey: string; accepted: boolean }) { this.db.prepare('INSERT INTO controls VALUES (?,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data').run(id, JSON.stringify(data)) }
  queue() { return (this.db.prepare('SELECT id,session_id AS sessionId,data,paused FROM queue ORDER BY position,rowid').all() as { id: string; sessionId: string; data: string; paused: number }[]).map(row => ({ id: row.id, sessionId: row.sessionId, command: JSON.parse(row.data), paused: Boolean(row.paused) })) }
  enqueue(command: { requestId: string; sessionId: string }, paused = false) { this.db.prepare('INSERT INTO queue VALUES (?,?,?,?,(SELECT COALESCE(MAX(position),0)+1 FROM queue))').run(command.requestId, command.sessionId, JSON.stringify(command), Number(paused)) }
  removeQueued(id: string) { this.db.prepare('DELETE FROM queue WHERE id=?').run(id) }
  updateQueued(id: string, command: unknown, paused: boolean) { this.db.prepare('UPDATE queue SET data=?,paused=? WHERE id=?').run(JSON.stringify(command), Number(paused), id) }
  moveQueuedUp(id: string) {
    const rows = this.db.prepare('SELECT id,position FROM queue ORDER BY position,rowid').all() as { id: string; position: number }[], index = rows.findIndex(row => row.id === id)
    if (index < 1) return
    this.db.exec('BEGIN'); try { this.db.prepare('UPDATE queue SET position=? WHERE id=?').run(rows[index - 1].position, id); this.db.prepare('UPDATE queue SET position=? WHERE id=?').run(rows[index].position, rows[index - 1].id); this.db.exec('COMMIT') } catch (error) { this.db.exec('ROLLBACK'); throw error }
  }
}
export const settled = (phase: string) => ['completed', 'failed', 'cancelled', 'interrupted'].includes(phase)
