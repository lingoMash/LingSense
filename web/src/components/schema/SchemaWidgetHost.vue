<script setup lang="ts">
import type { SchemaAction, SchemaNode } from '@/service/api/lingsense'
import { SCHEMA_CONTEXT } from './schema-context'
import { getSchemaWidget } from './widgets/registry'

defineOptions({ name: 'SchemaWidgetHost' })

const props = defineProps<{ node: SchemaNode }>()
const injected = inject(SCHEMA_CONTEXT)
if (!injected)
  throw new Error('schema context is missing')
const context = injected
const { t } = useI18n()

const widgetName = computed(() => String(props.node.props?.widget ?? ''))
const descriptor = computed(() => getSchemaWidget(widgetName.value))
const valuePath = computed(() => {
  const binding = props.node.props?.value
  return typeof binding === 'string' && binding.startsWith('$data.')
    ? binding.slice('$data.'.length)
    : ''
})

const componentProps = computed<Record<string, any>>(() => {
  const current = descriptor.value
  if (!current)
    return {}
  const result: Record<string, any> = { ...current.defaults }
  for (const key of current.allowedProps) {
    if (props.node.props && key in props.node.props)
      result[key] = props.node.props[key]
  }
  result[current.valueProp ?? 'value'] = context.resolve(props.node.props?.value) ?? null
  return result
})

const listeners = computed<Record<string, (payload: unknown) => void>>(() => {
  const current = descriptor.value
  if (!current)
    return {}
  return {
    [current.valueEvent ?? 'update:value']: (payload: unknown) => void onWidgetChange(payload),
  }
})

/** 值变化后先写回 `$data` 绑定路径，再顺序执行 onChange 动作链。 */
async function onWidgetChange(payload: unknown) {
  const current = descriptor.value
  if (!current)
    return
  const value = current.toValue ? current.toValue(payload) : payload
  if (valuePath.value)
    await context.run({ kind: 'set', path: valuePath.value, value })
  const actions = props.node.props?.onChange
  if (!Array.isArray(actions))
    return
  for (const action of actions as SchemaAction[])
    await context.run(action)
}
</script>

<template>
  <component
    :is="descriptor.component"
    v-if="descriptor"
    v-bind="componentProps"
    v-on="listeners"
  />
  <n-text v-else type="warning">
    {{ t('lingsense.schema.unknownWidget', { widget: widgetName || '-' }) }}
  </n-text>
</template>
