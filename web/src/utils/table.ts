import type { DataTableColumns } from 'naive-ui'

/**
 * 汇总列宽，作为 `scroll-x` 的显式值。
 *
 * Naive 在 `table-layout: fixed`（列上设置了 ellipsis）时不会自动横向滚动，
 * 列宽超出容器会把右侧列裁掉。显式给出 scroll-x 后，窄屏横向滚动、宽屏照常铺满。
 */
export function sumColumnWidth<T>(columns: DataTableColumns<T>): number {
  return columns.reduce((total, column) => total + Number(column.width ?? column.minWidth ?? 160), 0)
}
