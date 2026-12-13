import { request } from '../http'

interface ILogin {
  userName: string
  password: string
}

/**
 * 登录：契约见 PLAN §7.2，S12 落地。
 * 后端未上线前，开发期通过 `VITE_AUTH_BYPASS` 免登录（见 guard.ts）。
 */
export function fetchLogin(data: ILogin) {
  const methodInstance = request.Post<Service.ResponseResult<Api.Login.Info>>('/api/v1/auth/login', data)
  methodInstance.meta = {
    authRole: null,
  }
  return methodInstance
}
