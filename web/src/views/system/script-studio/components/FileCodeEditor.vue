<script setup lang="ts">
import type { Extension } from '@codemirror/state'
import { sql } from '@codemirror/lang-sql'
import { StreamLanguage } from '@codemirror/language'
import { rust } from '@codemirror/legacy-modes/mode/rust'
import { toml } from '@codemirror/legacy-modes/mode/toml'
import { Compartment, EditorState } from '@codemirror/state'
import { EditorView } from '@codemirror/view'
import { basicSetup } from 'codemirror'

defineOptions({ name: 'FileCodeEditor' })

const props = withDefaults(defineProps<{
  /** 文件内容（v-model）。 */
  modelValue: string
  /** 文件类型：决定语法高亮模式。 */
  language: EditorLanguage
  /** 是否只读。 */
  readonly?: boolean
  /** 编辑器无障碍标签。 */
  ariaLabel?: string
}>(), {
  readonly: false,
  ariaLabel: '',
})

const emit = defineEmits<{
  'update:modelValue': [value: string]
}>()

type EditorLanguage = 'toml' | 'rhai' | 'sql'

const host = ref<HTMLDivElement | null>(null)
const readOnlyCompartment = new Compartment()

/** 按文件类型返回语法高亮扩展；Rhai 与 Rust 语法近似。 */
function languageExtension(language: EditorLanguage): Extension {
  if (language === 'sql')
    return sql()
  if (language === 'toml')
    return StreamLanguage.define(toml)
  return StreamLanguage.define(rust)
}

/** 只读与可编辑的切换扩展。 */
function readOnlyExtensions(readonly: boolean): Extension {
  return [
    EditorState.readOnly.of(readonly),
    EditorView.editable.of(!readonly),
  ]
}

let view: EditorView | null = null

onMounted(() => {
  if (!host.value)
    return
  const contentAttributes: Record<string, string> = { spellcheck: 'false' }
  if (props.ariaLabel)
    contentAttributes['aria-label'] = props.ariaLabel
  view = new EditorView({
    parent: host.value,
    state: EditorState.create({
      doc: props.modelValue,
      extensions: [
        basicSetup,
        EditorState.tabSize.of(2),
        languageExtension(props.language),
        readOnlyCompartment.of(readOnlyExtensions(props.readonly)),
        EditorView.contentAttributes.of(contentAttributes),
        EditorView.updateListener.of((update) => {
          if (update.docChanged)
            emit('update:modelValue', update.state.doc.toString())
        }),
      ],
    }),
  })
})

watch(() => props.readonly, (readonly) => {
  view?.dispatch({
    effects: readOnlyCompartment.reconfigure(readOnlyExtensions(readonly)),
  })
})

watch(() => props.modelValue, (value) => {
  if (!view)
    return
  const current = view.state.doc.toString()
  if (current === value)
    return
  view.dispatch({
    changes: { from: 0, to: current.length, insert: value },
  })
})

onUnmounted(() => {
  view?.destroy()
  view = null
})
</script>

<template>
  <div ref="host" class="file-code-editor" :class="{ readonly }" />
</template>

<style scoped>
.file-code-editor {
  height: 100%;
  overflow: hidden;
  background: var(--code-color);
  border: 1px solid var(--divider-color);
  border-radius: 10px;
}

.file-code-editor :deep(.cm-editor) {
  height: 100%;
  font-family: var(--font-family-mono);
  font-size: 12px;
  color: var(--text-color-2);
  background: transparent;
}

.file-code-editor :deep(.cm-editor.cm-focused) {
  outline: none;
}

.file-code-editor :deep(.cm-scroller) {
  font-family: var(--font-family-mono);
  line-height: 1.6;
}

.file-code-editor :deep(.cm-gutters) {
  color: var(--text-color-3);
  background: transparent;
  border-right: 1px solid var(--divider-color);
}

.file-code-editor :deep(.cm-activeLine),
.file-code-editor :deep(.cm-activeLineGutter) {
  background: var(--hover-color);
}

.file-code-editor :deep(.cm-content) {
  caret-color: var(--text-color-1);
}
</style>
