//! Rhai 业务包与服务包运行时：编译缓存、Engine 池、Host API、`service.call`、限额与热更新。
//!
//! 脚本执行放在阻塞线程池中，Host API 以同步接口暴露 async 能力（PLAN §2.3）。
