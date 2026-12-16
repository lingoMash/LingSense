import type { FormInst } from 'naive-ui'

/**
 * 校验表单；失败时返回 `false` 而不是抛出拒绝。
 *
 * 页面提交入口统一使用该函数，避免必填项为空时产生未捕获的 Promise 拒绝，
 * 校验提示仍由 Naive UI 在字段下方展示。
 */
export async function validateForm(form?: FormInst | null): Promise<boolean> {
  if (!form)
    return false
  try {
    await form.validate()
    return true
  }
  catch {
    return false
  }
}
