<script setup lang="ts">
import { providerBrand } from './provider-brand'

const props = withDefaults(defineProps<{
  /** rig 供应商标识。 */
  vendor: string
  /** 覆盖展示文案（如自定义端点的本地化名称）；缺省用品牌名。 */
  label?: string
  /** 品牌徽标边长（像素）。 */
  size?: number
}>(), { size: 20 })

const brand = computed(() => providerBrand(props.vendor))
const text = computed(() => props.label ?? brand.value.name)
const initial = computed(() => (text.value.trim().charAt(0) || props.vendor.charAt(0) || '?').toUpperCase())
const initialFontSize = computed(() => Math.max(9, Math.round(props.size * 0.55)))
</script>

<template>
  <span class="provider-brand">
    <span
      class="provider-brand-mark"
      :class="{ 'provider-brand-mark--brand': brand.logo }"
      :style="{ width: `${size}px`, height: `${size}px` }"
      aria-hidden="true"
    >
      <component :is="brand.logo" v-if="brand.logo" class="provider-brand-logo" />
      <span v-else class="provider-brand-initial" :style="{ fontSize: `${initialFontSize}px` }">
        {{ initial }}
      </span>
    </span>
    <span v-if="text" class="provider-brand-name">{{ text }}</span>
  </span>
</template>

<style scoped>
.provider-brand {
  display: inline-flex;
  gap: 6px;
  align-items: center;
  min-width: 0;
}

.provider-brand-mark {
  display: inline-flex;
  flex: none;
  align-items: center;
  justify-content: center;
  box-sizing: border-box;
  overflow: hidden;
  background: var(--action-color);
  border: 1px solid var(--border-color);
  border-radius: 5px;
}

.provider-brand-mark--brand {
  padding: 2px;
  background: var(--ls-brand-logo-bg);
  border-color: var(--ls-brand-logo-border);
}

.provider-brand-logo {
  width: 100%;
  height: 100%;
}

.provider-brand-initial {
  font-weight: 600;
  line-height: 1;
  color: var(--text-color-2);
}

.provider-brand-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
