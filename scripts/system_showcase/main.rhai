// 系统脚本入口：把 demo_form 注册为独立页面、通用表单页与统计页。
// 页面只负责收集参数，校验、跨脚本调用与 KV 写入都在业务脚本中完成。

fn init(ctx, args) {
    ui.menu(#{
        key: "showcase",
        title: "互动示例",
        title_en: "Showcase",
        icon: "icon-park-outline:preview-open",
        order: 90
    });

    ui.page(#{
        key: "showcase.builder",
        title: "Schema 工作台",
        title_en: "Schema board",
        path: "/showcase/builder",
        script: "demo_form",
        entry: "submit",
        menu: "showcase",
        icon: "icon-park-outline:application-one",
        order: 6,
        view: "schema",
        description: "后端下发 UI Schema，前端用通用组件渲染表单、统计与结果，并执行声明式调用。",
        description_en: "Backend delivers a UI schema; generic frontend components render the form, stats and result and execute declarative actions.",
        schema: builder_schema()
    });

    ui.page(#{
        key: "showcase.board",
        title: "任务工作台",
        title_en: "Task board",
        path: "/showcase/board",
        script: "demo_form",
        entry: "submit",
        component: "showcase.board",
        menu: "showcase",
        icon: "icon-park-outline:preview-open",
        order: 5,
        view: "form",
        description: "独立 Vue 页面版本：表单、统计与结果卡片由页面组件渲染，数据仍来自 demo_form 与 KV。",
        description_en: "Standalone Vue page: form, stats and result cards are rendered by a dedicated component backed by demo_form and KV.",
        inputs: form_inputs()
    });

    ui.page(#{
        key: "showcase.submit",
        title: "表单提交",
        title_en: "Form submit",
        path: "/showcase/submit",
        script: "demo_form",
        entry: "submit",
        menu: "showcase",
        icon: "icon-park-outline:form",
        order: 10,
        view: "form",
        description: "通用脚本页版本：前端表单参数进入 demo_form，校验后调用 demo_echo、写入 KV，结果与日志回显到页面。",
        description_en: "Generic script page: frontend form input enters demo_form, which validates it, calls demo_echo, persists stats in KV and echoes logs.",
        inputs: form_inputs()
    });

    ui.page(#{
        key: "showcase.stats",
        title: "提交统计",
        title_en: "Submission stats",
        path: "/showcase/stats",
        script: "demo_form",
        entry: "stats",
        menu: "showcase",
        icon: "icon-park-outline:chart-histogram",
        order: 20,
        view: "json",
        description: "读取 demo_form 的 KV 命名空间，查看累计提交次数与最近一次提交。",
        description_en: "Reads the demo_form KV namespace for total submissions and the latest one.",
        inputs: [
            #{
                name: "args",
                label: "参数 JSON",
                label_en: "Arguments JSON",
                kind: "json",
                default_value: #{}
            }
        ]
    });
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

