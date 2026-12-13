<script setup lang="ts">
import type { SpikeEvent } from '@/service/api/lingsense'
import { streamSpikeChat } from '@/service'

interface ChatMessage {
  role: 'user' | 'assistant'
  content: string
}

const { t } = useI18n()

const messages = ref<ChatMessage[]>([])
const prompt = ref('')
const streaming = ref(false)
const errorMessage = ref('')
const usage = ref<{ inputTokens: number, outputTokens: number, estimated: boolean } | null>(null)
const listRef = ref<HTMLElement | null>(null)

let controller: AbortController | null = null

async function send() {
  const text = prompt.value.trim()
  if (!text || streaming.value)
    return

  errorMessage.value = ''
  usage.value = null
  messages.value.push({ role: 'user', content: text }, { role: 'assistant', content: '' })
  prompt.value = ''
  streaming.value = true
  controller = new AbortController()

  try {
    await streamSpikeChat(text, handleEvent, controller.signal)
  }
  catch (error) {
    errorMessage.value = (error as Error).name === 'AbortError'
      ? t('lingsense.chat.aborted')
      : (error as Error).message || t('lingsense.chat.error')
  }
  finally {
    streaming.value = false
    controller = null
  }
}

function handleEvent(event: SpikeEvent) {
  const assistant = messages.value[messages.value.length - 1]
  if (event.event === 'delta') {
    if (assistant)
      assistant.content += event.data?.text ?? ''
  }
  else if (event.event === 'usage') {
    usage.value = event.data
  }
  else if (event.event === 'error') {
    errorMessage.value = event.data?.message ?? t('lingsense.chat.error')
  }
}

function stop() {
  controller?.abort()
}

watch(
  () => messages.value[messages.value.length - 1]?.content,
  async () => {
    await nextTick()
    if (listRef.value)
      listRef.value.scrollTop = listRef.value.scrollHeight
  },
)
</script>

<template>
  <div class="p-4">
    <n-card :title="t('lingsense.chat.title')" :bordered="false">
      <n-alert type="info" :bordered="false" class="mb-4">
        {{ t('lingsense.chat.subtitle') }}
      </n-alert>

      <div ref="listRef" class="mb-4 max-h-60vh min-h-40 overflow-auto">
        <n-empty v-if="messages.length === 0" :description="t('lingsense.chat.empty')" />
        <div v-for="(message, index) in messages" :key="index" class="mb-3">
          <n-text depth="3" class="text-xs">
            {{ message.role === 'user' ? t('lingsense.chat.you') : t('lingsense.chat.assistant') }}
          </n-text>
          <n-text class="mt-1 block whitespace-pre-wrap">
            {{ message.content || (streaming && index === messages.length - 1 ? '…' : '') }}
          </n-text>
        </div>
      </div>

      <n-alert v-if="errorMessage" type="error" class="mb-4">
        {{ errorMessage }}
      </n-alert>

      <n-input
        v-model:value="prompt"
        type="textarea"
        :autosize="{ minRows: 3, maxRows: 6 }"
        :placeholder="t('lingsense.chat.placeholder')"
        :disabled="streaming"
        @keydown.ctrl.enter.prevent="send"
      />
      <n-space justify="space-between" align="center" class="mt-3">
        <n-space align="center">
          <template v-if="usage">
            <n-text depth="3" class="text-xs">
              {{ t('lingsense.chat.usage') }}：
            </n-text>
            <n-tag size="small">
              {{ t('lingsense.chat.inputTokens') }} {{ usage.inputTokens }}
            </n-tag>
            <n-tag size="small">
              {{ t('lingsense.chat.outputTokens') }} {{ usage.outputTokens }}
            </n-tag>
            <n-tag v-if="usage.estimated" size="small" type="warning">
              {{ t('lingsense.chat.estimated') }}
            </n-tag>
          </template>
        </n-space>
        <n-space>
          <n-button v-if="streaming" size="small" @click="stop">
            {{ t('lingsense.chat.stop') }}
          </n-button>
          <n-button type="primary" size="small" :loading="streaming" :disabled="!prompt.trim()" @click="send">
            {{ t('lingsense.chat.send') }}
          </n-button>
        </n-space>
      </n-space>
    </n-card>
  </div>
</template>

<style scoped>
.max-h-60vh {
  max-height: 60vh;
}
</style>
