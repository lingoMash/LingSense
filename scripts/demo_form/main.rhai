// 前端表单 → 业务脚本 → 跨脚本调用 → KV 持久化。
// 系统脚本 system_showcase 把 /showcase/submit 绑到 submit，前端按 inputs 组装 args；
// /showcase/stats 绑到 stats，读取同一 KV 命名空间。

fn submit(ctx, args) {
    let name = "LingSense";
    if "name" in args && type_of(args.name) == "string" {
        name = args.name;
    }

    let message = "来自前端页面的问候";
    if "message" in args && type_of(args.message) == "string" {
        message = args.message;
    }

    let priority = 3;
    if "priority" in args && type_of(args.priority) == "i64" {
        priority = args.priority;
    }

    let notify = true;
    if "notify" in args && type_of(args.notify) == "bool" {
        notify = args.notify;
    }

    let payload = #{};
    if "payload" in args {
        payload = args.payload;
    }

    let errors = validate_form(name, message, priority);
    if errors.len() > 0 {
        log.warn("demo_form rejected: " + errors.len().to_string() + " validation error(s)");
        return #{
            accepted: false,
            errors: errors,
            channel: ctx.channel,
            server_time_ms: time.now_ms()
        };
    }

    log.info("demo_form received name=" + name + ", priority=" + priority.to_string());

    let echoed = script.invoke("demo_echo", "run", #{
        name: name,
        message: message,
        priority: priority,
        from: "demo_form"
    });
    log.info("demo_form invoked demo_echo");

    let total = 1;
    let previous = kv.get("total");
    if type_of(previous) == "i64" {
        total = previous + 1;
    }

    let now = time.now_ms();
    kv.set("total", total);
    kv.set("last", #{
        name: name,
        message: message,
        priority: priority,
        notify: notify,
        payload: payload,
        channel: ctx.channel,
        at_ms: now
    });
    log.info("demo_form persisted submission #" + total.to_string());

    #{
        accepted: true,
        receipt: #{
            name: name,
            message: message,
            priority: priority,
            notify: notify,
            payload: payload
        },
        echo: echoed,
        stats: #{
            total: total,
            last_at_ms: now
        },
        channel: ctx.channel,
        server_time_ms: now
    }
}

fn stats(ctx, args) {
    #{
        total: kv.get("total"),
        last: kv.get("last"),
        keys: kv.list(),
        channel: ctx.channel,
        server_time_ms: time.now_ms()
    }
}

fn validate_form(name, message, priority) {
    let errors = [];
    if name.len() == 0 {
        errors.push("name 不能为空");
    }
    if name.len() > 64 {
        errors.push("name 不能超过 64 个字符");
    }
    if message.len() > 200 {
        errors.push("message 不能超过 200 个字符");
    }
    if priority < 1 || priority > 5 {
        errors.push("priority 必须在 1-5 之间");
    }
    errors
}
