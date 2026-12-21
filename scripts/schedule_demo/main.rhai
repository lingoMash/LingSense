// 定时任务示例入口：fn run(ctx, args)。
// 仅暴露给 schedule 通道，用于验证“定时任务 → 脚本入口”的调度与执行链路。

fn run(ctx, args) {
    log.info("schedule_demo invoked");
    #{
        message: "schedule demo ok",
        args: args,
        script: ctx.script,
        channel: ctx.channel,
        workspace_id: ctx.workspace_id,
        server_time_ms: time.now_ms()
    }
}
