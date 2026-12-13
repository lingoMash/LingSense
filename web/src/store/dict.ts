import { fetchRuntimeDict } from '@/service'

/** 运行时字典项。 */
export interface DictOption {
  label: string
  value: string
  tagType: string
}

/** 字典缓存：按编码懒加载，运行时视图来自后端。 */
export const useDictStore = defineStore('dict-store', {
  state: () => ({
    dicts: {} as Record<string, DictOption[]>,
    loading: {} as Record<string, boolean>,
  }),
  actions: {
    /** 读取字典项；force 为 true 时绕过缓存。 */
    async load(code: string, force = false): Promise<DictOption[]> {
      if (!force && this.dicts[code])
        return this.dicts[code]
      if (this.loading[code])
        return this.dicts[code] ?? []
      this.loading[code] = true
      try {
        const { isSuccess, data } = await fetchRuntimeDict(code)
        if (isSuccess && data) {
          this.dicts[code] = data
          return data
        }
        return []
      }
      finally {
        this.loading[code] = false
      }
    },
    /** 同步读取已缓存字典项。 */
    get(code: string): DictOption[] {
      return this.dicts[code] ?? []
    },
    /** 清空全部缓存。 */
    clear() {
      this.dicts = {}
    },
  },
})
