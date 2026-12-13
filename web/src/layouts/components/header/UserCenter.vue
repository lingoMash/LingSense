<script setup lang="ts">
import { useAuthStore } from '@/store'
import IconLogout from '~icons/icon-park-outline/logout'

const { t } = useI18n()

const { userInfo, logout } = useAuthStore()

const options = computed(() => [
  {
    label: t('app.loginOut'),
    key: 'loginOut',
    icon: () => h(IconLogout),
  },
])

const displayName = computed(() => {
  const user = userInfo?.user
  if (!user)
    return '?'
  return user.nickname || user.username || '?'
})

function handleSelect(key: string | number) {
  if (key === 'loginOut') {
    window.$dialog?.info({
      title: t('app.loginOutTitle'),
      content: t('app.loginOutContent'),
      positiveText: t('common.confirm'),
      negativeText: t('common.cancel'),
      onPositiveClick: () => {
        logout()
      },
    })
  }
}
</script>

<template>
  <n-dropdown
    trigger="click"
    :options="options"
    @select="handleSelect"
  >
    <n-avatar round class="cursor-pointer">
      <template #fallback>
        <div class="wh-full flex-center">
          {{ displayName.slice(0, 1) }}
        </div>
      </template>
    </n-avatar>
  </n-dropdown>
</template>

<style scoped></style>
