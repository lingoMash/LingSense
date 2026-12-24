import type { Component } from 'vue'
import AnthropicLogo from '~icons/logos/anthropic-icon'
import CopilotLogo from '~icons/logos/github-copilot'
import GeminiLogo from '~icons/logos/google-gemini-icon'
import DeepSeekLogo from '~icons/logos/deepseek-icon'
import GrokLogo from '~icons/logos/grok-icon'
import GroqLogo from '~icons/logos/groq'
import HuggingFaceLogo from '~icons/logos/hugging-face-icon'
import MiniMaxLogo from '~icons/logos/minimax-icon'
import MistralLogo from '~icons/logos/mistral-ai-icon'
import AzureLogo from '~icons/logos/microsoft-azure'
import MoonshotLogo from '~icons/logos/moonshot-ai-icon'
import OllamaLogo from '~icons/logos/ollama'
import OpenAiLogo from '~icons/logos/openai-icon'
import OpenCodeLogo from '~icons/logos/opencode-icon'
import OpenRouterLogo from '~icons/logos/openrouter-icon'
import PerplexityLogo from '~icons/logos/perplexity-icon'
import TogetherLogo from '~icons/logos/togetherai-icon'
import CohereLogo from '~icons/logos/cohere-icon'

/** 供应商品牌展示信息。 */
export interface ProviderBrand {
  /** 品牌展示名。 */
  name: string
  /** 品牌 logo；没有收录 logo 时由组件回退为首字母徽标。 */
  logo?: Component
}

/** rig 注册供应商（`ProviderId::vendor`）到品牌展示信息的映射。 */
const BRANDS: Record<string, ProviderBrand> = {
  'openai': { name: 'OpenAI', logo: OpenAiLogo },
  'docling': { name: 'Docling' },
  'azure.openai': { name: 'Azure OpenAI', logo: AzureLogo },
  'anthropic': { name: 'Anthropic', logo: AnthropicLogo },
  'gemini': { name: 'Google Gemini', logo: GeminiLogo },
  'deepseek': { name: 'DeepSeek', logo: DeepSeekLogo },
  'groq': { name: 'Groq', logo: GroqLogo },
  'hyperbolic': { name: 'Hyperbolic' },
  'mira': { name: 'Mira' },
  'perplexity': { name: 'Perplexity', logo: PerplexityLogo },
  'together': { name: 'Together AI', logo: TogetherLogo },
  'huggingface': { name: 'Hugging Face', logo: HuggingFaceLogo },
  'llamacpp': { name: 'llama.cpp' },
  'mistral': { name: 'Mistral AI', logo: MistralLogo },
  'openrouter': { name: 'OpenRouter', logo: OpenRouterLogo },
  'venice': { name: 'Venice AI' },
  'doubleword': { name: 'Doubleword' },
  'zai': { name: 'Z.ai' },
  'minimax': { name: 'MiniMax', logo: MiniMaxLogo },
  'moonshot': { name: 'Moonshot AI', logo: MoonshotLogo },
  'xiaomimimo': { name: 'Xiaomi MiMo' },
  'cohere': { name: 'Cohere', logo: CohereLogo },
  'ollama': { name: 'Ollama', logo: OllamaLogo },
  'opencode': { name: 'OpenCode Zen', logo: OpenCodeLogo },
  'opencode-go': { name: 'OpenCode Go', logo: OpenCodeLogo },
  'xai': { name: 'xAI', logo: GrokLogo },
  'chatgpt': { name: 'ChatGPT', logo: OpenAiLogo },
  'copilot': { name: 'GitHub Copilot', logo: CopilotLogo },
}

/** 按 rig 供应商标识取品牌展示信息；未收录的标识按原样回退。 */
export function providerBrand(vendor: string): ProviderBrand {
  return BRANDS[vendor] ?? { name: vendor }
}
