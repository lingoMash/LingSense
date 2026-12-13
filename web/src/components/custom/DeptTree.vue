<script setup lang="ts">
import type { TreeOption } from 'naive-ui'
import type { DepartmentRecord } from '@/service/api/system'
import { fetchDepartments } from '@/service'

/**
 * 统一部门树：上方按部门名称搜索，点击节点触发外部 select 事件。
 *
 * 默认自行请求部门列表，也可由调用方通过 data 传入（此时不再请求）。
 * <DeptTree @select="handleSelect" />
 * <DeptTree v-model:selected-id="deptId" :data="departments" :active-only="true" @select="handleSelect" />
 */
defineOptions({
  name: 'DeptTree',
})

const props = withDefaults(defineProps<{
  /** 部门数据；不传时组件自行请求部门列表 */
  data?: DepartmentRecord[]
  /** 仅展示启用状态的部门 */
  activeOnly?: boolean
  /** 数据加载后展开全部节点 */
  expandAll?: boolean
  /** 搜索框占位文案 */
  searchPlaceholder?: string
  /** 树区域最大高度，超出后内部滚动 */
  maxHeight?: string
}>(), {
  expandAll: true,
})

const emit = defineEmits<{
  /** 点击部门节点时触发 */
  select: [record: DepartmentRecord]
}>()

/** 树节点在部门记录之外补充 naive-ui 需要的 key / label 字段。 */
interface DeptTreeNode extends TreeOption {
  key: string
  label: string
  record: DepartmentRecord
  children?: DeptTreeNode[]
}

const { t } = useI18n()

/** 选中的部门 ID，支持 v-model:selected-id */
const selectedId = defineModel<string | null>('selectedId', { default: null })

const remoteRecords = ref<DepartmentRecord[]>([])
const loading = ref(false)
const keyword = ref('')
const expandedKeys = ref<string[]>([])

const records = computed(() => {
  const list = props.data ?? remoteRecords.value
  return props.activeOnly ? list.filter(item => item.status === 'active') : list
})

const treeData = computed<DeptTreeNode[]>(() => {
  const nodes = buildTree(records.value, null)
  const pattern = keyword.value.trim().toLowerCase()
  return pattern ? filterTree(nodes, pattern) : nodes
})

const nodeMap = computed(() => new Map(collectNodes(treeData.value).map(node => [node.key, node])))
const selectedKeys = computed<string[]>(() => (selectedId.value ? [selectedId.value] : []))
const placeholder = computed(() => props.searchPlaceholder ?? t('components.deptTree.searchPlaceholder'))

// 异步数据下 default-expand-all 不生效，统一由数据变化驱动展开范围。
watch(treeData, (nodes) => {
  const expandableKeys = collectExpandableKeys(nodes)
  expandedKeys.value = keyword.value.trim() || props.expandAll
    ? expandableKeys
    : expandedKeys.value.filter(key => expandableKeys.includes(key))
}, { immediate: true })

// 选中项变化时会先抛出 update:selected-keys；用它避免同一次点击重复回调。
let selectedByTree = false

onMounted(() => {
  if (!props.data)
    refresh()
})

/** 重新拉取部门列表；仅在组件自行加载数据（未传 data）时生效。 */
async function refresh() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchDepartments()
    if (isSuccess && data)
      remoteRecords.value = data
  }
  finally {
    loading.value = false
  }
}

function buildTree(list: DepartmentRecord[], parentId: string | null): DeptTreeNode[] {
  return list
    .filter(item => (item.parentId ?? null) === parentId)
    .sort((left, right) => left.sort - right.sort)
    .map((item) => {
      const children = buildTree(list, item.id)
      return children.length
        ? { key: item.id, label: item.name, record: item, children }
        : { key: item.id, label: item.name, record: item }
    })
}

/** 保留命中部门及其祖先；命中节点本身不再展开未命中的子部门。 */
function filterTree(nodes: DeptTreeNode[], pattern: string): DeptTreeNode[] {
  const result: DeptTreeNode[] = []
  for (const node of nodes) {
    const children = node.children ? filterTree(node.children, pattern) : []
    const matched = node.label.toLowerCase().includes(pattern)
      || (node.record.nameEn ?? '').toLowerCase().includes(pattern)
    if (!matched && !children.length)
      continue
    result.push(children.length ? { ...node, children } : { ...node, children: undefined })
  }
  return result
}

function collectNodes(nodes: DeptTreeNode[]): DeptTreeNode[] {
  return nodes.flatMap(node => [node, ...(node.children ? collectNodes(node.children) : [])])
}

function collectExpandableKeys(nodes: DeptTreeNode[]): string[] {
  return nodes.flatMap(node => node.children?.length
    ? [node.key, ...collectExpandableKeys(node.children)]
    : [])
}

function handleSelectedKeys(keys: Array<string | number>) {
  const key = keys[0]
  const node = key === undefined || key === null ? undefined : nodeMap.value.get(String(key))
  selectedId.value = node?.key ?? null
  if (!node)
    return
  selectedByTree = true
  emit('select', node.record)
  queueMicrotask(() => {
    selectedByTree = false
  })
}

/** 再次点击已选中部门不会触发 update:selected-keys，这里补齐点击回调。 */
function nodeProps({ option }: { option: TreeOption }) {
  return {
    onClick: () => {
      if (selectedByTree)
        return
      const node = option as DeptTreeNode
      selectedId.value = node.key
      emit('select', node.record)
    },
  }
}

defineExpose({ refresh })
</script>

<template>
  <div class="flex flex-col gap-2">
    <n-input
      v-model:value="keyword"
      clearable
      :placeholder="placeholder"
    >
      <template #prefix>
        <icon-park-outline-search />
      </template>
    </n-input>
    <n-spin :show="loading">
      <n-scrollbar :style="maxHeight ? { maxHeight } : undefined">
        <n-tree
          block-line
          :cancelable="false"
          :data="treeData"
          :selected-keys="selectedKeys"
          :expanded-keys="expandedKeys"
          :node-props="nodeProps"
          @update:selected-keys="handleSelectedKeys"
          @update:expanded-keys="(keys: Array<string | number>) => (expandedKeys = keys.map(String))"
        />
      </n-scrollbar>
    </n-spin>
  </div>
</template>
