# 15. 下一步

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[14-directory-structure.md](14-directory-structure.md) ｜ 下一章：[16-references.md](16-references.md)


1. ADR 已冻结为 M0 基线（11 篇 `Accepted`，owner `lm_mmmmm`，21 与 22 合并为 0006）；非架构级决策直接采用建议默认值，不再逐条确认。
2. 按 v0.2 的 M0 执行：workspace + 最小流式对话 + Rhai 沙箱 + MinIO 预签名 + 调度租约/DST + 前端连通 + **端到端切片 + 崩溃恢复 + NFR 基线 + 依赖审计**。
3. M0 门通过后进入 M1，先落可恢复 run loop 骨架（`run_steps` + 动作台账 + 审批 + 预算 + kill switch），再铺页面与业务能力。
4. 每个里程碑结束写 `docs/gates/M{n}.md` 并复测 10.1 的指标；门不通过就停在原地修，不把问题带进下一阶段。

---
