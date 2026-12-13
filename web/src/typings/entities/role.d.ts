/// <reference path="../global.d.ts"/>

/* 角色数据库表字段 */
namespace Entity {
  /** 权限码（P1 起与后端权限码统一，不再限制固定角色名）。 */
  type RoleType = string

  interface Role {
    /** 用户id */
    id?: number
    /** 用户名 */
    role?: RoleType
  }
}
