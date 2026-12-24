import type { KnowledgeIndexStatus } from '@/service/api/knowledge'

/** 知识库文档索引状态对应的 i18n 文案 key。 */
export function knowledgeStatusKey(status: KnowledgeIndexStatus) {
  if (status === 'indexed')
    return 'knowledge.statusIndexed'
  if (status === 'failed')
    return 'knowledge.statusFailed'
  if (status === 'running')
    return 'knowledge.statusRunning'
  return 'knowledge.statusPending'
}

/** 知识库文档索引状态对应的标签类型。 */
export function knowledgeStatusTagType(
  status: KnowledgeIndexStatus,
): 'default' | 'info' | 'warning' | 'success' | 'error' {
  if (status === 'indexed')
    return 'success'
  if (status === 'failed')
    return 'error'
  if (status === 'running')
    return 'warning'
  return 'info'
}
