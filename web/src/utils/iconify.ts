import type { IconifyIcon } from '@iconify/vue/offline'
import { addCollection } from '@iconify/vue/offline'

interface IconParkIconSet {
  prefix: string
  icons: Record<string, IconifyIcon>
}

interface IconParkMetadata {
  categories?: Record<string, string[]>
}

export interface IconParkCatalog {
  icons: string[]
  categories: Record<string, string[]>
}

let iconSetPromise: Promise<IconParkIconSet> | null = null

/**
 * 解析并注册本地 IconPark 图标集。
 *
 * 使用 `@iconify/vue/offline` + 打包进产物的图标数据，动态图标不再请求
 * api.iconify.design，私有化离线部署也能正常显示菜单与图标选择器。
 */
export function ensureIconParkIcons(): Promise<IconParkIconSet> {
  if (!iconSetPromise) {
    iconSetPromise = import('@iconify-json/icon-park-outline/icons.json?raw').then(({ default: raw }) => {
      const iconSet = JSON.parse(raw) as IconParkIconSet
      addCollection(iconSet)
      return iconSet
    })
  }
  return iconSetPromise
}

/** 图标选择器需要的图标名称与分类。 */
export async function loadIconParkCatalog(): Promise<IconParkCatalog> {
  const [iconSet, metadataModule] = await Promise.all([
    ensureIconParkIcons(),
    import('@iconify-json/icon-park-outline/metadata.json?raw'),
  ])
  const metadata = JSON.parse(metadataModule.default) as IconParkMetadata
  return {
    icons: Object.keys(iconSet.icons),
    categories: metadata.categories ?? {},
  }
}
