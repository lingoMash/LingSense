<script setup lang="ts">
import type { MessageSendErrors, MessageSendField, MessageSendForm, RecipientSelectOption } from './model'
import { fetchMessageRecipients, sendInboxMessage } from '@/service'
import {
  createMessageSendForm,
  loadRecipientSelectOptions,
  submitMessageSend,
} from './model'

const { t } = useI18n()

const form = reactive<MessageSendForm>(createMessageSendForm())
const fieldErrors = ref<MessageSendErrors>({})
const submitError = ref('')
const submitting = ref(false)

const recipientOptions = ref<RecipientSelectOption[]>([])
const recipientsLoading = ref(false)
const recipientsLoaded = ref(false)
const recipientsError = ref(false)

const levelOptions = computed(() => [
  { label: t('system.messageSend.levelInfo'), value: 'info' },
  { label: t('system.messageSend.levelSuccess'), value: 'success' },
  { label: t('system.messageSend.levelWarning'), value: 'warning' },
  { label: t('system.messageSend.levelError'), value: 'error' },
])

onMounted(() => {
  void loadRecipients()
})

watch(form, () => {
  if (Object.keys(fieldErrors.value).length > 0)
    fieldErrors.value = {}
  if (submitError.value)
    submitError.value = ''
}, { deep: true })

function statusOf(field: MessageSendField): 'error' | undefined {
  return fieldErrors.value[field] ? 'error' : undefined
}

function feedbackOf(field: MessageSendField): string | undefined {
  const key = fieldErrors.value[field]
  return key ? t(key) : undefined
}

function handleRecipientModeChange(value: string | number | boolean) {
  if (value === 'users' && !recipientsLoaded.value && !recipientsLoading.value)
    void loadRecipients()
}

async function loadRecipients() {
  if (recipientsLoading.value)
    return
  recipientsLoading.value = true
  recipientsError.value = false
  const outcome = await loadRecipientSelectOptions(() => fetchMessageRecipients({ silent: true }))
  recipientOptions.value = outcome.options
  recipientsLoaded.value = outcome.ok
  recipientsError.value = !outcome.ok
  recipientsLoading.value = false
}

function resetForm() {
  Object.assign(form, createMessageSendForm())
  fieldErrors.value = {}
  submitError.value = ''
}

async function submit() {
  if (submitting.value)
    return
  fieldErrors.value = {}
  submitError.value = ''
  submitting.value = true
  try {
    const outcome = await submitMessageSend(form, payload => sendInboxMessage(payload))
    if (!outcome.ok) {
      if (outcome.errors) {
        fieldErrors.value = outcome.errors
        return
      }
      submitError.value = outcome.message || t('system.messageSend.failed')
      return
    }
    window.$message?.success(t('system.messageSend.sent', { count: outcome.recipientCount ?? 0 }))
    Object.assign(form, createMessageSendForm())
  }
  finally {
    submitting.value = false
  }
}
</script>

<template>
  <div class="system-page message-send-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('system.messageSend.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.messageSend.subtitle') }}
        </p>
      </div>
    </header>

    <n-card :bordered="false" class="form-panel">
      <n-form label-placement="top" :model="form" class="send-form">
        <n-form-item
          :label="t('system.messageSend.kind')"
          :validation-status="statusOf('kind')"
          :feedback="feedbackOf('kind')"
        >
          <n-radio-group v-model:value="form.kind">
            <n-radio-button value="notification">
              {{ t('system.messageSend.kindNotification') }}
            </n-radio-button>
            <n-radio-button value="message">
              {{ t('system.messageSend.kindMessage') }}
            </n-radio-button>
            <n-radio-button value="todo">
              {{ t('system.messageSend.kindTodo') }}
            </n-radio-button>
          </n-radio-group>
        </n-form-item>

        <n-form-item
          :label="t('system.messageSend.recipients')"
          :validation-status="statusOf('recipients')"
          :feedback="feedbackOf('recipients')"
        >
          <div class="recipient-field">
            <n-radio-group
              v-model:value="form.recipientMode"
              @update:value="handleRecipientModeChange"
            >
              <n-radio-button value="all">
                {{ t('system.messageSend.recipientsAll') }}
              </n-radio-button>
              <n-radio-button value="users">
                {{ t('system.messageSend.recipientsUsers') }}
              </n-radio-button>
            </n-radio-group>
            <template v-if="form.recipientMode === 'users'">
              <n-alert
                v-if="recipientsError"
                type="error"
                :bordered="false"
                class="recipient-alert"
              >
                {{ t('system.messageSend.recipientsLoadFailed') }}
              </n-alert>
              <n-button
                v-if="recipientsError"
                text
                size="tiny"
                type="primary"
                class="recipient-retry"
                :loading="recipientsLoading"
                @click="loadRecipients"
              >
                {{ t('system.messageSend.recipientsRetry') }}
              </n-button>
              <n-select
                v-model:value="form.userIds"
                multiple
                filterable
                clearable
                :max-tag-count="3"
                :options="recipientOptions"
                :loading="recipientsLoading"
                :placeholder="t('system.messageSend.recipientsPlaceholder')"
              />
            </template>
          </div>
        </n-form-item>

        <n-form-item
          :label="t('system.messageSend.messageTitle')"
          :validation-status="statusOf('title')"
          :feedback="feedbackOf('title')"
        >
          <n-input
            v-model:value="form.title"
            clearable
            show-count
            :maxlength="200"
            :placeholder="t('system.messageSend.messageTitlePlaceholder')"
          />
        </n-form-item>

        <n-form-item
          :label="t('system.messageSend.messageContent')"
          :validation-status="statusOf('content')"
          :feedback="feedbackOf('content')"
        >
          <n-input
            v-model:value="form.content"
            type="textarea"
            show-count
            :maxlength="10000"
            :autosize="{ minRows: 6, maxRows: 14 }"
            :placeholder="t('system.messageSend.messageContentPlaceholder')"
          />
        </n-form-item>

        <n-form-item
          :label="t('system.messageSend.level')"
          :validation-status="statusOf('level')"
          :feedback="feedbackOf('level')"
        >
          <n-select
            v-model:value="form.level"
            class="level-select"
            :options="levelOptions"
          />
        </n-form-item>

        <n-alert v-if="submitError" type="error" :bordered="false" class="submit-error">
          {{ submitError }}
        </n-alert>

        <div class="form-actions">
          <n-button :disabled="submitting" @click="resetForm">
            {{ t('system.common.reset') }}
          </n-button>
          <n-button type="primary" :loading="submitting" :disabled="submitting" @click="submit">
            {{ t('system.messageSend.submit') }}
          </n-button>
        </div>
      </n-form>
    </n-card>
  </div>
</template>

<style scoped>
.form-panel {
  max-width: 760px;
  border-radius: 14px;
}

.send-form {
  max-width: 680px;
}

.recipient-field {
  display: flex;
  flex-direction: column;
  gap: 10px;
  width: 100%;
}

.recipient-alert {
  width: 100%;
}

.recipient-retry {
  align-self: flex-start;
}

.level-select {
  width: 200px;
}

.submit-error {
  margin-bottom: 16px;
}

.form-actions {
  display: flex;
  gap: 10px;
  justify-content: flex-end;
}
</style>
