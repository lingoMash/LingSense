// Host API：kv.get / kv.set / kv.delete / kv.list。
// 仅当 manifest 声明 permissions.kv = true 时可用。

fn run(ctx, args) {
    let previous = kv.get("last");
    let value = time.now_ms();
    if "value" in args {
        value = args.value;
    }

    kv.set("last", #{
        value: value,
        at: time.now_ms(),
        by: ctx.channel
    });
    log.info("demo_kv stored last value");

    #{
        previous: previous,
        keys: kv.list(),
        server_time_ms: time.now_ms()
    }
}
