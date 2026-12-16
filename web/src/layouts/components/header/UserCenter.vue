<script setup lang="ts">
import type { FormInst, FormRules } from 'naive-ui'
import { changePassword } from '@/service'
import { useAuthStore } from '@/store'
import { validateForm } from '@/utils'
import IconLock from '~icons/icon-park-outline/lock'
import IconLogout from '~icons/icon-park-outline/logout'

const { t } = useI18n()

const { userInfo, logout } = useAuthStore()

const options = computed(() => [
  {
    label: t('app.changePassword'),
    key: 'changePassword',
    icon: () => h(IconLock),
  },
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

const passwordVisible = ref(false)
const saving = ref(false)
const formRef = ref<FormInst | null>(null)
const form = reactive({
  currentPassword: '',
  newPassword: '',
  confirmPassword: '',
})

/** 与后端密码策略一致：8–64 位，同时包含字母与数字，且不含空白。 */
const PASSWORD_PATTERN = /^(?=.*[a-z])(?=.*\d)\S{8,64}$/i

const rules = computed<FormRules>(() => ({
  currentPassword: {
    required: true,
    trigger: ['blur', 'input'],
    message: t('app.passwordRequired'),
  },
  newPassword: [
    {
      required: true,
      trigger: ['blur', 'input'],
      message: t('app.passwordRequired'),
    },
    {
      trigger: ['blur', 'input'],
      validator: (_rule, value: string) => PASSWORD_PATTERN.test(value),
      message: t('app.passwordRule'),
    },
  ],
  confirmPassword: [
    {
      required: true,
      trigger: ['blur', 'input'],
      message: t('app.passwordRequired'),
    },
    {
      trigger: ['blur', 'input'],
      validator: (_rule, value: string) => value === form.newPassword,
      message: t('app.passwordMismatch'),
    },
  ],
}))

function handleSelect(key: string | number) {
  if (key === 'changePassword') {
    Object.assign(form, { currentPassword: '', newPassword: '', confirmPassword: '' })
    passwordVisible.value = true
    return
  }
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

/** 修改密码：成功后服务端撤销全部会话，本地清理并回到登录页。 */
async function submitPassword() {
  if (!await validateForm(formRef.value))
    return
  saving.value = true
  try {
    // 网络异常时请求层返回 undefined，这里按失败处理，避免解构报错。
    const result = await changePassword({
      currentPassword: form.currentPassword,
      newPassword: form.newPassword,
    })
    if (!result?.isSuccess)
      return
    passwordVisible.value = false
    window.$message?.success(t('app.passwordChanged'))
    await logout(false)
  }
  finally {
    saving.value = false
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

  <n-modal
    v-model:show="passwordVisible"
    preset="card"
    :title="t('app.changePasswordTitle')"
    style="width: 420px; max-width: 92vw"
    :bordered="false"
  >
    <n-form
      ref="formRef"
      :model="form"
      :rules="rules"
      label-placement="top"
    >
      <n-form-item :label="t('app.currentPassword')" path="currentPassword">
        <n-input
          v-model:value="form.currentPassword"
          type="password"
          show-password-on="click"
        />
      </n-form-item>
      <n-form-item :label="t('app.newPassword')" path="newPassword">
        <n-input
          v-model:value="form.newPassword"
          type="password"
          show-password-on="click"
        />
      </n-form-item>
      <n-form-item :label="t('app.confirmPassword')" path="confirmPassword">
        <n-input
          v-model:value="form.confirmPassword"
          type="password"
          show-password-on="click"
        />
      </n-form-item>
    </n-form>
    <template #footer>
      <n-space justify="end">
        <n-button @click="passwordVisible = false">
          {{ t('common.cancel') }}
        </n-button>
        <n-button type="primary" :loading="saving" @click="submitPassword">
          {{ t('common.confirm') }}
        </n-button>
      </n-space>
    </template>
  </n-modal>
</template>

<style scoped></style>
