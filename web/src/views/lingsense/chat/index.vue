<script setup lang="ts">
import { streamSpikeChat } from '@/service'
import { chatStreamEventToRealtimeMessage, createChatStartedMessage } from '@/realtime/chat-stream-adapter'
import { realtimeMessageHub } from '@/realtime/message-dispatcher'

interface ChatMessage {
  id: string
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

const conversationId = `local-${Date.now().toString(36)}`
let messageSeq = 0
const activeMessageId = ref<string | null>(null)
let controller: AbortController | null = null

// 统一消息分发：对话流事件按 chat.* 消息类型进入同一展示链路。
const stopRealtimeListener = realtimeMessageHub.onCategory('chat', (message) => {
  const targetId = message.data.messageId
  if (targetId !== activeMessageId.value)
    return
  if (message.type === 'chat.delta') {
    const assistant = messages.value.find(item => item.id === targetId)
    if (assistant)
      assistant.content += message.data.delta
  }
  else if (message.type === 'chat.usage') {
    usage.value = {
      inputTokens: message.data.inputTokens,
      outputTokens: message.data.outputTokens,
      estimated: message.data.estimated,
    }
  }
  else if (message.type === 'chat.failed') {
    errorMessage.value = message.data.message || t('lingsense.chat.error')
  }
})

onBeforeUnmount(() => {
  stopRealtimeListener()
})

async function send() {
  const text = prompt.value.trim()
  if (!text || streaming.value)
    return

  errorMessage.value = ''
  usage.value = null
  messageSeq += 1
  const messageId = `assistant-${messageSeq}`
  const userMessageId = `user-${messageSeq}`
  messages.value.push(
    { id: userMessageId, role: 'user', content: text },
    { id: messageId, role: 'assistant', content: '' },
  )
  prompt.value = ''
  streaming.value = true
  activeMessageId.value = messageId
  controller = new AbortController()

  realtimeMessageHub.dispatch(createChatStartedMessage({ conversationId, messageId, ts: Date.now() }))

  try {
    await streamSpikeChat(text, (event) => {
      const message = chatStreamEventToRealtimeMessage(event, {
        conversationId,
        messageId,
        ts: Date.now(),
      })
      if (message)
        realtimeMessageHub.dispatch(message)
    }, controller.signal)
  }
  catch (error) {
    errorMessage.value = (error as Error).name === 'AbortError'
      ? t('lingsense.chat.aborted')
      : (error as Error).message || t('lingsense.chat.error')
  }
  finally {
    streaming.value = false
    controller = null
    activeMessageId.value = null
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
  <div class="chat-page">
    <header class="chat-head">
      <div>
        <p class="chat-eyebrow">
          Spike
        </p>
        <h1>{{ t('lingsense.chat.title') }}</h1>
        <p class="chat-subtitle">
          {{ t('lingsense.chat.subtitle') }}
        </p>
      </div>
      <n-tag v-if="usage?.estimated" size="small" type="warning" :bordered="false">
        {{ t('lingsense.chat.estimated') }}
      </n-tag>
    </header>

    <div ref="listRef" class="chat-stream">
      <div v-if="messages.length === 0" class="chat-empty">
        <span class="chat-empty-mark">AI</span>
        <p class="chat-empty-title">
          {{ t('lingsense.chat.empty') }}
        </p>
        <p class="chat-empty-hint">
          {{ t('lingsense.chat.subtitle') }}
        </p>
      </div>

      <div
        v-for="(message, index) in messages"
        :key="message.id"
        class="chat-row"
        :class="`chat-row--${message.role}`"
      >
        <span class="chat-avatar">
          {{ message.role === 'user' ? '你' : 'AI' }}
        </span>
        <div class="chat-bubble">
          <span class="chat-meta">
            {{ message.role === 'user' ? t('lingsense.chat.you') : t('lingsense.chat.assistant') }}
          </span>
          <div class="chat-content">
            {{ message.content || (streaming && index === messages.length - 1 ? '…' : '') }}
          </div>
        </div>
      </div>
    </div>

    <n-alert v-if="errorMessage" type="error" class="chat-error">
      {{ errorMessage }}
    </n-alert>

    <footer class="chat-composer">
      <n-input
        v-model:value="prompt"
        type="textarea"
        :autosize="{ minRows: 2, maxRows: 6 }"
        :placeholder="t('lingsense.chat.placeholder')"
        :disabled="streaming"
        @keydown.ctrl.enter.prevent="send"
      />
      <div class="composer-bar">
        <div class="composer-usage">
          <template v-if="usage">
            <span class="composer-hint">{{ t('lingsense.chat.usage') }}：</span>
            <n-tag size="small" :bordered="false">
              {{ t('lingsense.chat.inputTokens') }} {{ usage.inputTokens }}
            </n-tag>
            <n-tag size="small" :bordered="false">
              {{ t('lingsense.chat.outputTokens') }} {{ usage.outputTokens }}
            </n-tag>
          </template>
          <span v-else class="composer-hint">Ctrl + Enter</span>
        </div>
        <div class="composer-actions">
          <n-button v-if="streaming" size="small" @click="stop">
            {{ t('lingsense.chat.stop') }}
          </n-button>
          <n-button type="primary" size="small" :loading="streaming" :disabled="!prompt.trim()" @click="send">
            {{ t('lingsense.chat.send') }}
          </n-button>
        </div>
      </div>
    </footer>
  </div>
</template>

<style scoped>
.chat-page {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 420px;
  overflow: hidden;
  background: var(--card-color);
  border: 1px solid var(--divider-color);
  border-radius: 18px;
  box-shadow: var(--ls-shadow-card);
}

.chat-head {
  display: flex;
  flex-wrap: wrap;
  gap: 16px;
  align-items: flex-start;
  justify-content: space-between;
  padding: 20px 24px 18px;
  border-bottom: 1px solid var(--divider-color);
}

.chat-eyebrow {
  margin: 0;
  font-size: 11px;
  font-weight: 600;
  color: var(--text-color-3);
  letter-spacing: 0.16em;
  text-transform: uppercase;
}

.chat-head h1 {
  margin: 6px 0 0;
  font-size: 19px;
  font-weight: 600;
  color: var(--text-color-1);
  letter-spacing: -0.01em;
}

.chat-subtitle {
  margin: 6px 0 0;
  font-size: 13px;
  color: var(--text-color-3);
}

.chat-stream {
  display: flex;
  flex: 1;
  flex-direction: column;
  padding: 22px 24px 8px;
  overflow-y: auto;
  background:
    radial-gradient(70% 40% at 100% 0%, rgba(24, 160, 88, 0.045), transparent 70%),
    var(--body-color);
}

.chat-empty {
  display: flex;
  flex: 1;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  min-height: 0;
  text-align: center;
}

.chat-empty-mark {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 52px;
  height: 52px;
  font-size: 15px;
  font-weight: 600;
  color: var(--primary-color);
  background: var(--action-color);
  border: 1px solid var(--divider-color);
  border-radius: 16px;
}

.chat-empty-title {
  margin: 16px 0 0;
  font-size: 14px;
  font-weight: 500;
  color: var(--text-color-2);
}

.chat-empty-hint {
  max-width: 30em;
  margin: 6px 0 0;
  font-size: 12px;
  color: var(--text-color-3);
}

.chat-row {
  display: flex;
  gap: 10px;
  align-items: flex-start;
  margin-bottom: 18px;
}

.chat-row--user {
  flex-direction: row-reverse;
}

.chat-avatar {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 30px;
  height: 30px;
  font-size: 11px;
  font-weight: 600;
  color: var(--text-color-2);
  background: var(--action-color);
  border: 1px solid var(--divider-color);
  border-radius: 10px;
}

.chat-row--user .chat-avatar {
  color: #fff;
  background: linear-gradient(135deg, var(--primary-color), var(--primary-color-pressed));
  border-color: transparent;
}

.chat-bubble {
  max-width: min(76%, 720px);
  padding: 11px 14px;
  background: var(--card-color);
  border: 1px solid var(--divider-color);
  border-radius: 14px 14px 14px 4px;
  box-shadow: 0 1px 2px rgba(20, 40, 30, 0.04);
}

.chat-row--user .chat-bubble {
  background: var(--action-color);
  border-radius: 14px 14px 4px;
}

.chat-meta {
  display: block;
  margin-bottom: 5px;
  font-size: 11px;
  color: var(--text-color-3);
}

.chat-content {
  font-size: 14px;
  line-height: 1.75;
  color: var(--text-color-1);
  white-space: pre-wrap;
  word-break: break-word;
}

.chat-error {
  margin: 0 24px 12px;
}

.chat-composer {
  padding: 14px 18px 16px;
  background: var(--card-color);
  border-top: 1px solid var(--divider-color);
}

.composer-bar {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  align-items: center;
  justify-content: space-between;
  margin-top: 10px;
}

.composer-usage {
  display: flex;
  gap: 6px;
  align-items: center;
}

.composer-hint {
  font-size: 12px;
  color: var(--text-color-3);
}

.composer-actions {
  display: flex;
  gap: 8px;
  align-items: center;
}

@media (max-width: 700px) {
  .chat-stream {
    padding: 16px 14px 8px;
  }

  .chat-head {
    padding: 16px;
  }

  .chat-composer {
    padding: 12px;
  }

  .chat-bubble {
    max-width: 84%;
  }
}
</style>
