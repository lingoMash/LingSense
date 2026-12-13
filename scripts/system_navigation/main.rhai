// 系统脚本入口：fn init(ctx, args)。
// 加载顺序保证此时所有业务脚本都已编译完成，script.list() 可读取完整注册表。

fn init(ctx, args) {
    ui.menu(#{
        key: "extensions",
        title: "扩展脚本",
        title_en: "Extensions",
        icon: "icon-park-outline:extension",
        order: 100
    });

    let scripts = script.list();
    for item in scripts {
        if item.kind == "script" && item.exposure.contains("frontend") {
            ui.page(#{
                key: item.id,
                title: item.name,
                title_en: item.name_en,
                path: "/extensions/" + item.id,
                script: item.id,
                menu: "extensions",
                order: item.load_order,
                view: "json",
                description: item.description,
                description_en: item.description_en,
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
    }
}
