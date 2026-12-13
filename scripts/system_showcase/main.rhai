// 系统脚本入口：示例表单、Schema 与页面组件代码保留。
// 前端菜单已按要求清空：只保留「系统管理」，这里不再注册「互动示例」菜单与页面。
// 需要恢复时从 git 历史取回注册代码。

fn init(ctx, args) {
    // 不注册任何前端菜单或页面。
}

fn form_inputs() {
    [
        #{
            name: "name",
            label: "名称",
            label_en: "Name",
            kind: "string",
            default_value: "LingSense",
            placeholder: "1-64 个字符",
            placeholder_en: "1-64 characters"
        },
        #{
            name: "message",
            label: "留言",
            label_en: "Message",
            kind: "string",
            default_value: "来自前端页面的问候",
            placeholder: "最多 200 个字符",
            placeholder_en: "Up to 200 characters"
        },
        #{
            name: "priority",
            label: "优先级",
            label_en: "Priority",
            kind: "number",
            default_value: 3,
            placeholder: "1-5",
            placeholder_en: "1-5"
        },
        #{
            name: "notify",
            label: "需要回执",
            label_en: "Notify",
            kind: "boolean",
            default_value: true
        },
        #{
            name: "payload",
            label: "附加 JSON",
            label_en: "Payload JSON",
            kind: "json",
            default_value: #{ source: "frontend" }
        }
    ]
}

// Schema 页面：组件树由后端下发，前端通用组件负责渲染与执行。
fn builder_schema() {
    let inputs = [];
    for input in form_inputs() {
        inputs.push(schema_input(input));
    }

    let stats_grid = #{
        type: "grid",
        props: #{ columns: 3, gap: 12 },
        children: [
            stat_card(#{ zh: "累计提交", en: "Total submissions" }, "$data.stats.total"),
            stat_card(#{ zh: "最近提交人", en: "Latest name" }, "$data.stats.last.name"),
            stat_card(#{ zh: "最近通道", en: "Latest channel" }, "$data.stats.last.channel")
        ]
    };

    let submit_action = #{
        kind: "invoke",
        entry: "submit",
        form: "task",
        bind: "result",
        onSuccess: [
            #{ kind: "invoke", entry: "stats", bind: "stats", track: "none" }
        ]
    };
    let submit_button = #{
        type: "button",
        props: #{
            text: #{ zh: "提交任务", en: "Submit task" },
            type: "primary",
            action: submit_action
        }
    };
    let form_card = #{
        type: "card",
        props: #{ title: #{ zh: "填写任务", en: "Task details" } },
        children: [
            #{ type: "form", props: #{ name: "task" }, children: inputs },
            #{ type: "actions", children: [submit_button] }
        ]
    };

    let error_alert = #{
        type: "alert",
        props: #{
            when: "$error",
            type: "error",
            title: #{ zh: "脚本执行失败", en: "Invocation failed" },
            source: "$error"
        }
    };
    let result_node = #{
        type: "result",
        props: #{
            source: "$result",
            emptyText: #{ zh: "提交后查看结果", en: "Submit to see the result" }
        }
    };
    let result_card = #{
        type: "card",
        props: #{ title: #{ zh: "执行结果", en: "Result" } },
        children: [error_alert, result_node]
    };

    let logs_card = #{
        type: "card",
        props: #{ title: #{ zh: "脚本日志", en: "Script logs" } },
        children: [
            #{
                type: "logs",
                props: #{
                    source: "$logs",
                    emptyText: #{ zh: "暂无日志", en: "No logs" }
                }
            }
        ]
    };

    let main_grid = #{
        type: "grid",
        props: #{ columns: 2, gap: 16 },
        children: [form_card, result_card]
    };

    #{
        type: "page",
        props: #{
            gap: 16,
            onMount: [
                #{ kind: "invoke", entry: "stats", bind: "stats", track: "none" }
            ]
        },
        children: [stats_grid, main_grid, logs_card]
    }
}

fn stat_card(label, binding) {
    #{
        type: "card",
        children: [
            #{ type: "stat", props: #{ label: label, value: binding } }
        ]
    }
}

fn schema_input(input) {
    let props = #{
        name: input.name,
        label: #{ zh: input.label, en: input.label_en },
        kind: input.kind,
        default_value: input.default_value
    };
    if type_of(input.placeholder) == "string" {
        props["placeholder"] = #{ zh: input.placeholder, en: input.placeholder_en };
    }
    #{ type: "input", props: props }
}

