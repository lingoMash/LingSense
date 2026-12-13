// 跨脚本调用：目标脚本必须先在 manifest 的 requires 中声明。
// 嵌套调用共享截止时间、操作数预算与调用次数上限。

fn run(ctx, args) {
    let name = "LingSense";
    if "name" in args {
        name = args.name;
    }

    let inner = script.invoke("demo_echo", "run", #{
        name: name,
        from: "demo_caller"
    });

    #{
        caller: ctx.script,
        inner: inner,
        server_time_ms: time.now_ms()
    }
}
