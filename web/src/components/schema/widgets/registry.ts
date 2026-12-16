import type { Component } from 'vue'
import DeptTree from '@/components/custom/DeptTree.vue'

/** Schema 挂件描述：把已有通用组件适配为受控的 `widget` 节点。 */
export interface SchemaWidgetDescriptor {
  /** 实际渲染的组件。 */
  component: Component
  /** 接收受控值的 prop 名，默认 `value`。 */
  valueProp?: string
  /** 组件值变更事件名，默认 `update:value`。 */
  valueEvent?: string
  /** 把组件事件载荷转换为写入 `$data` 的值。 */
  toValue?: (payload: unknown) => unknown
  /** 允许 Schema 透传的 props 白名单。 */
  allowedProps: string[]
  /** 组件默认 props。 */
  defaults?: Record<string, unknown>
}

/** 已注册挂件；名称与后端 `SCHEMA_WIDGET_PROPS` 保持一致。 */
const widgets: Record<string, SchemaWidgetDescriptor> = {
  deptTree: {
    component: DeptTree,
    valueProp: 'selectedId',
    valueEvent: 'select',
    toValue: payload => (payload as { id?: string } | null)?.id ?? null,
    allowedProps: ['activeOnly', 'expandAll', 'searchPlaceholder', 'maxHeight'],
    defaults: { activeOnly: true },
  },
}

/** 按 Schema 中的 `widget` 名称取挂件描述；未注册返回 undefined。 */
export function getSchemaWidget(name: string): SchemaWidgetDescriptor | undefined {
  return widgets[name]
}
