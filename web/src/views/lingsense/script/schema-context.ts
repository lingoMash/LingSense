import type { ComputedRef, InjectionKey } from 'vue'
import type { SchemaAction, ScriptLog } from '@/service/api/lingsense'

/** Schema 页面运行期状态，供绑定表达式解析。 */
export interface SchemaState {
  /** 最近一次被跟踪的调用结果。 */
  result: any
  /** 最近一次被跟踪的调用日志。 */
  logs: ScriptLog[]
  /** 最近一次调用错误。 */
  error: string
  /** 最近一次调用耗时与操作数。 */
  meta: {
    durationMs: number | null
    operations: number | null
  }
  /** 动作 bind 写入的数据，对应 `$data.<name>`。 */
  data: Record<string, any>
}

/** Schema 组件共享上下文。 */
export interface SchemaContext {
  state: SchemaState
  forms: Record<string, Record<string, any>>
  formKinds: Record<string, Record<string, string>>
  loading: ComputedRef<boolean>
  resolve: (expression: unknown) => any
  run: (action: SchemaAction) => Promise<void>
}

/** 注入键；页面提供，节点消费。 */
export const SCHEMA_CONTEXT: InjectionKey<SchemaContext> = Symbol('lingsense-schema-context')
