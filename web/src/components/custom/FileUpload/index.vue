<script setup lang="ts">
import type { UploadCustomRequestOptions, UploadFileInfo, UploadSettledFileInfo } from 'naive-ui'
import type { FileRecord, FileUploadResult } from '@/service/api/file'
import {
  checkFileHash,
  computeFileHash,
  downloadFile,
  fetchFile,
  uploadFile,
} from '@/service'

// 统一上传组件契约：v-model 接收文件 ID（多选为 ID 数组），业务字段直接保存；
// 编辑场景传入已有 ID 即自动回显，可下载或移除，不会删除服务端文件。
interface Props {
  /** 文件 ID；单选为字符串，多选为字符串数组。 */
  modelValue?: string | string[] | null
  /** 是否允许一次选择多个文件。 */
  multiple?: boolean
  /** 多选时的数量上限。 */
  maxCount?: number
  /** 目标目录；缺省为根目录。 */
  folderId?: string | null
  /** 文件选择过滤，如 `.pdf,.docx`。 */
  accept?: string
  /** 禁用上传与删除。 */
  disabled?: boolean
  /** 是否在上传前计算 SHA-256 并预检，命中直接返回文件 ID。 */
  precheck?: boolean
  /** 是否展示文件列表。 */
  showFileList?: boolean
}

const props = withDefaults(defineProps<Props>(), {
  modelValue: null,
  multiple: false,
  maxCount: undefined,
  folderId: null,
  accept: undefined,
  disabled: false,
  precheck: true,
  showFileList: true,
})

const emit = defineEmits<{
  'update:modelValue': [value: string | string[] | null]
  'change': [ids: string[]]
  'uploaded': [payload: FileUploadResult]
}>()

const { t } = useI18n()

const fileList = ref<UploadFileInfo[]>([])
const records = ref<Record<string, FileRecord>>({})
/** Naive Upload 内部文件 ID → 业务文件 ID。 */
const uploadIds = new Map<string, string>()
const currentIds = ref<string[]>([])

const limit = computed(() => (props.multiple ? props.maxCount : 1))

watch(
  () => props.modelValue,
  (value) => {
    const next = normalizeValue(value)
    if (sameIds(next, currentIds.value))
      return
    currentIds.value = next
    void rebuild(next)
  },
  { immediate: true, deep: true },
)

/** 自定义上传：先 hash 预检，未命中再走单文件上传接口。 */
function customRequest(options: UploadCustomRequestOptions) {
  // 目录在选中文件时锁定，避免上传过程中切换目录导致落点漂移。
  const folderId = props.folderId
  void handleUpload(options, folderId)
}

async function handleUpload(
  { file, onFinish, onError, onProgress }: UploadCustomRequestOptions,
  folderId: string | null | undefined,
) {
  const raw = file.file
  if (!raw) {
    onError()
    return
  }
  try {
    const result = await resolveUpload(raw, onProgress, folderId)
    records.value[result.file.id] = result.file
    uploadIds.set(file.id, result.file.id)
    const index = fileList.value.findIndex(item => item.id === file.id)
    if (index >= 0) {
      fileList.value[index] = {
        ...fileList.value[index],
        name: result.file.originalName,
        status: 'finished',
        percentage: 100,
      }
    }
    remember(result.file.id)
    emit('uploaded', result)
    onFinish()
  }
  catch {
    // 具体错误文案已由服务层统一提示
    onError()
  }
}

/** 预检命中直接返回已有文件；否则上传并在服务端再次按 hash 兜底去重。 */
async function resolveUpload(
  raw: File,
  onProgress: (event: { percent: number }) => void,
  folderId: string | null | undefined,
): Promise<FileUploadResult> {
  if (props.precheck) {
    onProgress({ percent: 1 })
    const hash = await computeFileHash(raw)
    if (hash) {
      const { isSuccess, data } = await checkFileHash(hash)
      if (isSuccess && data?.exists && data.file)
        return { file: data.file, deduplicated: true }
    }
  }
  return uploadFile(raw, {
    folderId,
    onProgress: percent => onProgress({ percent }),
  })
}

/** 记录新文件 ID 并同步到 v-model。 */
function remember(id: string) {
  const next = props.multiple
    ? Array.from(new Set([...currentIds.value, id]))
    : [id]
  currentIds.value = next
  emitValue(next)
}

/** 移除列表项：只解除业务字段引用，不删除服务端文件。 */
function handleRemove({ file }: { file: UploadSettledFileInfo }) {
  const fileId = uploadIds.get(file.id) ?? file.id
  uploadIds.delete(file.id)
  const next = currentIds.value.filter(id => id !== fileId)
  currentIds.value = next
  emitValue(next)
  return true
}

/** 列表下载按钮：带鉴权取回二进制后交给浏览器保存。 */
async function handleDownload(file: UploadSettledFileInfo) {
  const fileId = uploadIds.get(file.id) ?? file.id
  if (!fileId)
    return false
  try {
    await downloadFile(fileId)
  }
  catch {
    // 服务层已提示错误
  }
  return false
}

/** 按外部 v-model 重建列表；缓存未命中时拉取元数据。 */
async function rebuild(ids: string[]) {
  const missing = ids.filter(id => !records.value[id])
  await Promise.all(missing.map(async (id) => {
    const { isSuccess, data } = await fetchFile(id)
    if (isSuccess && data)
      records.value[id] = data
  }))
  uploadIds.clear()
  fileList.value = ids
    .map(id => records.value[id])
    .filter((record): record is FileRecord => Boolean(record))
    .map(record => ({
      id: record.id,
      name: record.originalName,
      status: 'finished' as const,
      percentage: 100,
      file: null,
    }))
}

function emitValue(ids: string[]) {
  emit('update:modelValue', props.multiple ? ids : (ids[0] ?? null))
  emit('change', ids)
}

function normalizeValue(value: string | string[] | null | undefined): string[] {
  if (Array.isArray(value))
    return value.filter(Boolean)
  return value ? [value] : []
}

function sameIds(left: string[], right: string[]) {
  return left.length === right.length && left.every((id, index) => id === right[index])
}
</script>

<template>
  <n-upload
    v-model:file-list="fileList"
    :multiple="multiple"
    :max="limit"
    :accept="accept"
    :disabled="disabled"
    :show-file-list="showFileList"
    :show-download-button="showFileList"
    :custom-request="customRequest"
    :on-remove="handleRemove"
    :on-download="handleDownload"
  >
    <slot name="trigger">
      <n-button size="small" :disabled="disabled">
        {{ t('components.fileUpload.select') }}
      </n-button>
    </slot>
  </n-upload>
</template>
