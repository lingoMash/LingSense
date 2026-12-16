/**
 * 前后端通信加密：SM2 包裹随机 SM4 会话密钥 + SM4-CBC 加密正文 + SM3 摘要防篡改。
 *
 * 协议（请求头 `X-Encrypted: sm2+sm4+sm3`）与后端 `crates/lingsense-api/src/crypto.rs` 一致：
 * - `X-Encrypted-Key`：SM2 公钥加密 32 位十六进制 SM4 会话密钥后的密文（含 `04` 前缀）；
 * - 请求 / 响应体：`base64(IV || SM4-CBC(PKCS7) 密文 || SM3 摘要)`，响应沿用请求的会话密钥；
 * - 摘要为 32 字节，取 `SM3(会话密钥 || IV || 密文)`，校验通过后才解密；
 * - 公钥由后端 `GET /api/v1/crypto/public-key` 下发，按页面会话缓存。
 */
import smCrypto from 'sm-crypto'

const { sm2, sm3, sm4 } = smCrypto

const BLOCK_SIZE = 16
const IV_SIZE = 16
const SM4_KEY_SIZE = 16
const SM3_TAG_SIZE = 32
const PUBLIC_KEY_PATH = '/api/v1/crypto/public-key'

/** 标记请求 / 响应正文是否加密的 HTTP 头。 */
export const ENCRYPTED_HEADER = 'X-Encrypted'
/** 承载 SM2 包裹后的 SM4 会话密钥的请求头。 */
export const ENCRYPTED_KEY_HEADER = 'X-Encrypted-Key'
/** 当前唯一支持的算法标识。 */
export const ENCRYPTION_ALGORITHM = 'sm2+sm4+sm3'

/** 单次请求的加密结果。 */
export interface RequestEncryption {
  /** SM4 会话密钥（32 位十六进制），用于解密本次响应。 */
  keyHex: string
  /** 请求体密文：`base64(IV || SM4-CBC 密文)`。 */
  body: string
  /** SM2 包裹后的 SM4 密钥（十六进制，含 `04` 前缀）。 */
  encryptedKey: string
}

let publicKeyPromise: Promise<string | null> | null = null

/** 获取后端 SM2 公钥；未启用或接口不可用时返回 `null`（按明文通信）。结果按页面会话缓存。 */
export function resolvePublicKey(baseURL: string): Promise<string | null> {
  if (!publicKeyPromise) {
    publicKeyPromise = fetchPublicKey(baseURL).catch(() => {
      publicKeyPromise = null
      return null
    })
  }
  return publicKeyPromise
}

async function fetchPublicKey(baseURL: string): Promise<string | null> {
  const base = baseURL.replace(/\/$/, '')
  const response = await fetch(`${base}${PUBLIC_KEY_PATH}`)
  if (!response.ok)
    return null
  const body = await response.json().catch(() => null)
  const data = body && typeof body === 'object' && 'data' in body ? body.data : body
  if (
    !data?.enabled
    || data.algorithm !== ENCRYPTION_ALGORITHM
    || typeof data.publicKey !== 'string'
    || !data.publicKey
  ) {
    return null
  }
  return data.publicKey
}

/** 生成随机 SM4 会话密钥并用 SM2 公钥包裹，同时用 SM4-CBC 加密请求正文并附 SM3 摘要。 */
export function encryptRequest(plaintext: string, publicKey: string): RequestEncryption {
  const keyHex = randomHex(SM4_KEY_SIZE)
  const ivHex = randomHex(IV_SIZE)
  const cipherHex = sm4.encrypt(plaintext, keyHex, { mode: 'cbc', iv: ivHex }) as string
  const keyBytes = hexToBytes(keyHex)
  const ivBytes = hexToBytes(ivHex)
  const cipherBytes = hexToBytes(cipherHex)
  const tagBytes = hexToBytes(sm3([...keyBytes, ...ivBytes, ...cipherBytes]) as string)
  const payload = new Uint8Array(ivBytes.length + cipherBytes.length + tagBytes.length)
  payload.set(ivBytes)
  payload.set(cipherBytes, ivBytes.length)
  payload.set(tagBytes, ivBytes.length + cipherBytes.length)
  // sm-crypto 的 SM2 密文去掉 C1 的 04 前缀；后端按 SEC1 未压缩点解析，这里补回。
  const encryptedKey = `04${sm2.doEncrypt(keyHex, publicKey, 1)}`
  return { keyHex, body: bytesToBase64(payload), encryptedKey }
}

/** 校验 SM3 摘要后解密后端响应：`base64(IV || SM4-CBC 密文 || SM3 摘要)`。 */
export function decryptResponse(encoded: string, keyHex: string): string {
  const payload = base64ToBytes(encoded.trim())
  if (payload.length < IV_SIZE + BLOCK_SIZE + SM3_TAG_SIZE)
    throw new Error('ciphertext is too short')
  const ivBytes = payload.subarray(0, IV_SIZE)
  const cipherBytes = payload.subarray(IV_SIZE, payload.length - SM3_TAG_SIZE)
  if (cipherBytes.length % BLOCK_SIZE !== 0)
    throw new Error('ciphertext length is not a multiple of block size')
  const tagHex = bytesToHex(payload.subarray(payload.length - SM3_TAG_SIZE))
  const expectedHex = sm3([...hexToBytes(keyHex), ...ivBytes, ...cipherBytes]) as string
  if (expectedHex !== tagHex)
    throw new Error('sm3 digest mismatch')
  return sm4.decrypt(bytesToHex(cipherBytes), keyHex, { mode: 'cbc', iv: bytesToHex(ivBytes) }) as string
}

/** 响应头是否声明正文已加密。 */
export function isEncryptedResponse(response: Response): boolean {
  return response.headers.get(ENCRYPTED_HEADER)?.trim().toLowerCase() === ENCRYPTION_ALGORITHM
}

function randomHex(length: number): string {
  const bytes = new Uint8Array(length)
  globalThis.crypto.getRandomValues(bytes)
  return bytesToHex(bytes)
}

function bytesToHex(bytes: Uint8Array): string {
  return Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('')
}

function hexToBytes(hex: string): Uint8Array {
  const bytes = new Uint8Array(hex.length / 2)
  for (let index = 0; index < bytes.length; index++)
    bytes[index] = Number.parseInt(hex.slice(index * 2, index * 2 + 2), 16)
  return bytes
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = ''
  const chunkSize = 0x8000
  for (let offset = 0; offset < bytes.length; offset += chunkSize)
    binary += String.fromCharCode(...bytes.subarray(offset, offset + chunkSize))
  return btoa(binary)
}

function base64ToBytes(text: string): Uint8Array {
  const binary = atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index++)
    bytes[index] = binary.charCodeAt(index)
  return bytes
}
