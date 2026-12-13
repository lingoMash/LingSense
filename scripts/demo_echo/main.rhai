// 标准入口：fn run(ctx, args)。
// ctx 为只读调用上下文，args 为调用方传入的 JSON（Rhai map）。

fn run(ctx, args) {
    log.info("demo_echo invoked");
    #{
        echo: args,
        script: ctx.script,
        channel: ctx.channel,
        workspace_id: ctx.workspace_id,
        server_time_ms: time.now_ms(),
        trace_id: uuid.v7(),
        platform: platform.info(),
        payload_json: json.stringify(#{ source: "demo_echo", ok: true })
    }
}
