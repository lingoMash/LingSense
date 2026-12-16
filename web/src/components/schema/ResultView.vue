<script setup lang="ts">
defineOptions({ name: 'ResultView' })

const props = withDefaults(defineProps<{ value: unknown, depth?: number }>(), {
  depth: 0,
})

const { t } = useI18n()

/** 超过该深度后不再展开，直接展示 JSON 文本。 */
const MAX_DEPTH = 6
/** 数组最多展开的条目数。 */
const MAX_ITEMS = 20
/** 超过该长度的字符串按代码块展示。 */
const MAX_INLINE_TEXT = 160

const kind = computed(() => {
  if (props.value === null || props.value === undefined)
    return 'null'
  if (Array.isArray(props.value))
    return 'array'
  return typeof props.value
})

const entries = computed(() => {
  if (kind.value !== 'object')
    return []
  return Object.entries(props.value as Record<string, unknown>).map(([key, value]) => ({
    key,
    value,
  }))
})

const items = computed<unknown[]>(() => (Array.isArray(props.value) ? props.value : []))
const visibleItems = computed(() => items.value.slice(0, MAX_ITEMS))
const truncated = computed(() => items.value.length > MAX_ITEMS)
const primitiveItems = computed(() =>
  items.value.every(item => item === null || typeof item !== 'object'),
)

const text = computed(() => (typeof props.value === 'string' ? props.value : ''))
const longText = computed(
  () => text.value.length > MAX_INLINE_TEXT || text.value.includes('\n'),
)

/** 形如 JSON 的字符串直接解析后按结构渲染。 */
const parsedText = computed<unknown>(() => {
  if (kind.value !== 'string')
    return null
  const trimmed = text.value.trim()
  if (!trimmed.startsWith('{') && !trimmed.startsWith('['))
    return null
  try {
    return JSON.parse(trimmed)
  }
  catch {
    return null
  }
})

const fallbackJson = computed(() => {
  try {
    return JSON.stringify(props.value, null, 2)
  }
  catch {
    return String(props.value)
  }
})

function formatPrimitive(value: unknown) {
  if (value === null || value === undefined)
    return 'null'
  return String(value)
}
</script>

<template>
  <span v-if="kind === 'null'" class="result-muted">—</span>

  <n-tag v-else-if="kind === 'boolean'" size="small" :type="value === true ? 'success' : 'default'">
    {{ value === true ? 'true' : 'false' }}
  </n-tag>

  <span v-else-if="kind === 'number'" class="result-scalar">{{ value }}</span>

  <template v-else-if="kind === 'string'">
    <ResultView v-if="parsedText !== null" :value="parsedText" :depth="depth + 1" />
    <pre v-else-if="longText" class="result-pre">{{ text }}</pre>
    <span v-else class="result-scalar">{{ text || '—' }}</span>
  </template>

  <pre v-else-if="depth >= MAX_DEPTH" class="result-pre">{{ fallbackJson }}</pre>

  <div v-else-if="kind === 'array'" class="result-array">
    <n-text v-if="items.length === 0" depth="3">
      []
    </n-text>
    <n-space v-else-if="primitiveItems" :size="4" class="result-tags">
      <n-tag v-for="(item, index) in visibleItems" :key="index" size="small">
        {{ formatPrimitive(item) }}
      </n-tag>
    </n-space>
    <template v-else>
      <n-card
        v-for="(item, index) in visibleItems"
        :key="index"
        size="small"
        class="result-item"
      >
        <template #header>
          <n-text depth="3">
            #{{ index + 1 }}
          </n-text>
        </template>
        <ResultView :value="item" :depth="depth + 1" />
      </n-card>
      <n-text v-if="truncated" depth="3" class="result-more">
        {{ t('lingsense.script.moreItems', { count: items.length - visibleItems.length }) }}
      </n-text>
    </template>
  </div>

  <n-descriptions
    v-else-if="kind === 'object' && entries.length > 0"
    :column="depth === 0 ? 2 : 1"
    size="small"
    bordered
    class="result-object"
  >
    <n-descriptions-item v-for="entry in entries" :key="entry.key" :label="entry.key">
      <ResultView :value="entry.value" :depth="depth + 1" />
    </n-descriptions-item>
  </n-descriptions>

  <n-text v-else-if="kind === 'object'" depth="3">
    { }
  </n-text>

  <pre v-else class="result-pre">{{ fallbackJson }}</pre>
</template>

<style scoped>
.result-scalar {
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 13px;
  word-break: break-all;
  white-space: pre-wrap;
}

.result-pre {
  margin: 0;
  padding: 8px 10px;
  overflow: auto;
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  word-break: break-all;
  background: rgba(127, 127, 127, 0.08);
  border-radius: 6px;
}

.result-object,
.result-array {
  width: 100%;
}

.result-tags {
  row-gap: 4px;
}

.result-item {
  margin-bottom: 8px;
}

.result-item:last-of-type {
  margin-bottom: 0;
}

.result-more {
  display: block;
  margin-top: 6px;
}

.result-muted {
  color: var(--n-text-color-3, rgba(127, 127, 127, 0.8));
}
</style>
