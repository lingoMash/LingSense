declare module 'sm-crypto' {
  interface Sm4Options {
    padding?: 'pkcs#7' | 'pkcs#5' | 'none'
    mode?: 'cbc' | 'ecb'
    iv?: string | number[]
    output?: 'string' | 'array'
  }

  interface Sm2 {
    doEncrypt: (msg: string | number[] | Uint8Array, publicKey: string, cipherMode?: 0 | 1) => string
    doDecrypt: (encryptData: string, privateKey: string, cipherMode?: 0 | 1, options?: { output?: 'string' | 'array' }) => string | number[]
    generateKeyPairHex: () => { publicKey: string, privateKey: string }
    getPublicKeyFromPrivateKey: (privateKey: string) => string
    verifyPublicKey: (publicKey: string) => boolean
  }

  interface Sm4 {
    encrypt: (input: string | number[] | Uint8Array, key: string | number[], options?: Sm4Options) => string | number[]
    decrypt: (input: string | number[] | Uint8Array, key: string | number[], options?: Sm4Options) => string | number[]
  }

  const smCrypto: {
    sm2: Sm2
    sm3: (input: string | number[], options?: { key?: string }) => string
    sm4: Sm4
  }

  export default smCrypto
}
