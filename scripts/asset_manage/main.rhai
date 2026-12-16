// 资产领用示例脚本：schema 生成功能页面，其余入口提供查询、新建与审核，
// 记录保存在脚本 KV 命名空间（按 workspace + package 隔离）。

fn schema(ctx, args) {
    let on_mount = [action_list()];
    let header_actions = [
        button_node("刷新", "Refresh", "", action_list()),
        button_with_permission(
            "新建领用",
            "New Requisition",
            "primary",
            set_show(true),
            "asset_manage_create"
        )
    ];
    let page_props = #{
        gap: 16,
        onMount: on_mount,
        headerActions: header_actions,
        aside: dept_tree_aside()
    };
    let children = [
        records_card(),
        create_modal()
    ];
    #{ type: "page", props: page_props, children: children }
}

fn dept_tree_widget() {
    let props = #{
        widget: "deptTree",
        value: "$data.deptId",
        activeOnly: true,
        onChange: [action_list()]
    };
    #{ type: "widget", props: props }
}

fn dept_tree_aside() {
    let card_props = #{ title: text("组织架构", "Organization") };
    let card = #{ type: "card", props: card_props, children: [dept_tree_widget()] };
    [card]
}

fn text(zh, en) {
    #{ zh: zh, en: en }
}

fn action_list() {
    let args = #{ deptId: "$data.deptId" };
    #{ kind: "invoke", entry: "list", args: args, bind: "list" }
}

fn set_show(value) {
    #{ kind: "set", path: "showForm", value: value }
}

fn button_node(zh, en, kind, action) {
    button_with_permission(zh, en, kind, action, "")
}

fn button_with_permission(zh, en, kind, action, permission) {
    let props = #{ text: text(zh, en), action: action };
    if kind != "" {
        props["type"] = kind;
    }
    if permission != "" {
        props["permission"] = permission;
    }
    #{ type: "button", props: props }
}

fn input_node(name, zh, en, kind) {
    let props = #{ name: name, label: text(zh, en), kind: kind };
    #{ type: "input", props: props }
}

fn keyword_input() {
    let props = #{
        name: "keyword",
        label: text("关键字", "Keyword"),
        kind: "string",
        wide: true,
        placeholder: text("资产名称 / 编号 / 领用人", "Asset / code / person")
    };
    #{ type: "input", props: props }
}

fn status_input() {
    let props = #{
        name: "status",
        label: text("状态", "Status"),
        kind: "select",
        placeholder: text("全部状态", "All statuses"),
        dict: "asset_status"
    };
    #{ type: "input", props: props }
}

fn urgent_switch() {
    let action = #{ kind: "set", path: "onlyUrgent", value: "$value" };
    let props = #{
        label: text("仅看加急", "Urgent only"),
        value: "$data.onlyUrgent",
        action: action
    };
    #{ type: "switch", props: props }
}

fn search_action() {
    let args = #{ onlyUrgent: "$data.onlyUrgent", deptId: "$data.deptId" };
    #{ kind: "invoke", entry: "list", form: "filter", args: args, bind: "list" }
}

fn reset_action() {
    let cleared = ["onlyUrgent", "deptId"];
    let follow = [action_list()];
    #{ kind: "reset", form: "filter", data: cleared, onSuccess: follow }
}

fn filter_form() {
    let reset_props = #{
        text: text("重置", "Reset"),
        quaternary: true,
        action: reset_action()
    };
    let reset = #{ type: "button", props: reset_props };
    let search = button_node("搜索", "Search", "", search_action());
    let actions = #{ type: "actions", children: [reset, search] };
    let children = [keyword_input(), status_input(), urgent_switch(), actions];
    let form_props = #{ name: "filter", inline: true };
    #{ type: "form", props: form_props, children: children }
}

fn row_approve() {
    let args = #{ id: "$row.id", decision: "approved" };
    let follow = [action_list()];
    let action = #{ kind: "invoke", entry: "approve", args: args, onSuccess: follow };
    let confirm = #{ title: text("确认通过该领用申请？", "Approve this requisition?") };
    #{
        text: text("通过", "Approve"),
        when: "$row.canApprove",
        permission: "asset_manage_approve",
        confirm: confirm,
        action: action
    }
}

fn row_reject() {
    let args = #{ id: "$row.id", decision: "rejected" };
    let follow = [action_list()];
    let action = #{ kind: "invoke", entry: "approve", args: args, onSuccess: follow };
    #{
        text: text("驳回", "Reject"),
        type: "error",
        when: "$row.canApprove",
        permission: "asset_manage_approve",
        action: action
    }
}

fn urgent_column() {
    let on_success = [action_list()];
    let args = #{ id: "$row.id", urgent: "$value" };
    let action = #{ kind: "invoke", entry: "set_urgent", args: args, onSuccess: on_success };
    let props = #{
        key: "urgent",
        title: text("加急", "Urgent"),
        type: "switch",
        width: 96,
        permission: "asset_manage_set_urgent",
        action: action
    };
    props
}

fn records_card() {
    let c1 = #{ key: "code", title: text("资产编号", "Code"), width: 140 };
    let c2 = #{ key: "name", title: text("资产名称", "Asset"), width: 180 };
    let c3 = #{ key: "person", title: text("领用人", "Person"), width: 100 };
    let c4 = #{ key: "date", title: text("领用日期", "Date"), type: "datetime", width: 170 };
    let c5 = #{
        key: "status",
        title: text("状态", "Status"),
        type: "tag",
        dict: "asset_status",
        width: 110
    };
    let c6 = urgent_column();
    let c7 = #{
        key: "note",
        title: text("备注", "Note"),
        width: 220,
        ellipsis: true
    };
    let columns = [c1, c2, c3, c4, c5, c6, c7];
    let row_actions = [row_approve(), row_reject()];
    let table_props = #{
        source: "$data.list.records",
        columns: columns,
        selectable: true,
        rowActions: row_actions
    };
    let table_node = #{ type: "table", props: table_props };
    #{ type: "card", children: [filter_form(), table_node] }
}

fn create_name_input() {
    let props = #{
        name: "name",
        label: text("资产名称", "Asset name"),
        kind: "string",
        wide: true,
        placeholder: text("请输入资产名称", "Enter asset name")
    };
    #{ type: "input", props: props }
}

fn asset_type_options() {
    [
        #{ label: text("笔记本", "Laptop"), value: "笔记本" },
        #{ label: text("显示器", "Monitor"), value: "显示器" },
        #{ label: text("办公桌椅", "Furniture"), value: "办公桌椅" },
        #{ label: text("其他", "Other"), value: "其他" }
    ]
}

fn create_type_input() {
    let options = asset_type_options();
    let props = #{
        name: "type",
        label: text("资产类型", "Asset type"),
        kind: "select",
        default_value: "笔记本",
        options: options
    };
    #{ type: "input", props: props }
}

fn create_note_input() {
    let props = #{
        name: "note",
        label: text("备注", "Note"),
        kind: "textarea",
        wide: true,
        placeholder: text("请输入备注", "Optional note")
    };
    #{ type: "input", props: props }
}

fn submit_action() {
    let hide = set_show(false);
    let follow = [hide, action_list()];
    let args = #{ deptId: "$data.deptId" };
    #{ kind: "invoke", entry: "create", form: "create", args: args, onSuccess: follow }
}

fn create_notice() {
    let content = text(
        "领用须知：提交申请后由资产管理员审核，审核通过后请携带工牌到行政部领取资产，并在领用登记表上签字确认。若资产需要外带或跨部门调拨，请在备注中说明用途与预计归还日期。",
        "Requisition notice: after submission, the asset administrator will review the request. Once approved, please bring your badge to the administration office to collect the asset and sign the register. For off-site use or cross-department transfer, describe the purpose and expected return date in the note."
    );
    let props = #{ text: content, maxLines: 2, collapsible: true, depth: 3 };
    #{ type: "text", props: props }
}

fn create_modal() {
    let name_input = create_name_input();
    let type_input = create_type_input();
    let person_input = input_node("person", "领用人", "Person", "string");
    let date_input = input_node("date", "领用日期", "Date", "date");
    let note_input = create_note_input();
    let cancel = button_node("取消", "Cancel", "", set_show(false));
    let submit = button_with_permission(
        "提交领用",
        "Submit",
        "primary",
        submit_action(),
        "asset_manage_create"
    );
    let actions = #{ type: "actions", children: [cancel, submit] };
    let fields = [name_input, type_input, person_input, date_input, note_input, actions];
    let form = #{ type: "form", props: #{ name: "create" }, children: fields };
    let modal_props = #{
        title: text("新建领用", "New Requisition"),
        show: "$data.showForm",
        width: 620
    };
    #{ type: "modal", props: modal_props, children: [create_notice(), form] }
}

fn default_dept_id() {
    // 根部门「总部」ID 来自 20261216000100_baseline.sql 的固定种子值。
    "4193001"
}

fn seed_records(now) {
    [
        #{ id: "1", code: "ZC-2026-0018", name: "ThinkPad X1 笔记本", person: "张伟",
           date: now - 3 * 86400000, status: "pending", urgent: true, deptId: default_dept_id(),
           note: "研发部新员工入职设备，需预装开发环境与安全客户端，领用后请 IT 完成资产编号登记。",
           canApprove: true },
        #{ id: "2", code: "ZC-2026-0017", name: "DELL 27 寸显示器", person: "李娜",
           date: now - 4 * 86400000, status: "approved", urgent: false, deptId: default_dept_id(),
           note: "设计师双屏办公扩展显示器，随主设备一同领用并登记。",
           canApprove: false },
        #{ id: "3", code: "ZC-2026-0016", name: "人体工学椅", person: "王强",
           date: now - 5 * 86400000, status: "pending", urgent: false, deptId: default_dept_id(),
           note: "长期伏案岗位更换人体工学椅，需回收旧椅并登记资产标签。",
           canApprove: true },
        #{ id: "4", code: "ZC-2026-0015", name: "MacBook Pro 14", person: "赵敏",
           date: now - 6 * 86400000, status: "rejected", urgent: false, deptId: "",
           note: "外借测试机，因库存不足已驳回。",
           canApprove: false },
        #{ id: "5", code: "ZC-2026-0014", name: "升降办公桌", person: "陈晨",
           date: now - 7 * 86400000, status: "approved", urgent: false, deptId: "",
           note: "工位改造配置升降桌，已安装完成。",
           canApprove: false }
    ]
}

fn with_can_approve(record) {
    record["canApprove"] = record.status == "pending";
    if !("deptId" in record) {
        // 旧演示数据缺少部门字段时归入根部门，避免部门筛选后列表丢失记录。
        record["deptId"] = default_dept_id();
    }
    if !("urgent" in record) {
        record["urgent"] = record.id == "1";
    }
    if !("note" in record) {
        record["note"] = "领用资产「" + record.name + "」用于日常办公，需在领用后完成资产编号登记与领用人签字确认。";
    } else if record.note == "" {
        record["note"] = "领用资产「" + record.name + "」用于日常办公，需在领用后完成资产编号登记与领用人签字确认。";
    }
    record
}

fn resolve_records(stored, now) {
    if type_of(stored) == "array" && stored.len() > 0 {
        return stored;
    }
    seed_records(now)
}

fn stats(ctx, args) {
    let stored = kv.get("records");
    let records = resolve_records(stored, time.now_ms());
    if !(type_of(stored) == "array" && stored.len() > 0) {
        kv.set("records", records);
    }
    let pending = 0;
    let approved = 0;
    for record in records {
        if record.status == "pending" {
            pending += 1;
        }
        if record.status == "approved" {
            approved += 1;
        }
    }
    #{ total: records.len(), pending: pending, approved: approved }
}

fn list(ctx, args) {
    let keyword = "";
    if "keyword" in args && type_of(args.keyword) == "string" {
        keyword = args.keyword;
    }
    let status = "";
    if "status" in args && type_of(args.status) == "string" {
        status = args.status;
    }
    let only_urgent = false;
    if "onlyUrgent" in args && type_of(args.onlyUrgent) == "bool" {
        only_urgent = args.onlyUrgent;
    }
    let dept_id = "";
    if "deptId" in args && type_of(args.deptId) == "string" {
        dept_id = args.deptId;
    }
    let stored = kv.get("records");
    let records = resolve_records(stored, time.now_ms());
    if !(type_of(stored) == "array" && stored.len() > 0) {
        kv.set("records", records);
    }
    let filtered = [];
    for record in records {
        let item = with_can_approve(record);
        let match_keyword = keyword == ""
            || item.name.contains(keyword)
            || item.code.contains(keyword)
            || item.person.contains(keyword);
        let match_status = status == "" || item.status == status;
        let match_urgent = !only_urgent || item.urgent == true;
        let match_dept = dept_id == "" || item.deptId == dept_id;
        if match_keyword && match_status && match_urgent && match_dept {
            filtered.push(item);
        }
    }
    log.info("asset_manage listed " + filtered.len().to_string() + " record(s)");
    let result = #{ records: filtered, total: filtered.len() };
    result
}

fn create(ctx, args) {
    let name = "";
    if "name" in args && type_of(args.name) == "string" {
        name = args.name;
    }
    let person = "";
    if "person" in args && type_of(args.person) == "string" {
        person = args.person;
    }
    if name == "" || person == "" {
        log.warn("asset_manage rejected: name and person are required");
        return #{ ok: false, error: "missing_fields" };
    }
    let asset_type = "笔记本";
    if "type" in args && type_of(args.type) == "string" && args.type != "" {
        asset_type = args.type;
    }
    let date_ms = time.now_ms();
    if "date" in args && type_of(args.date) == "i64" {
        date_ms = args.date;
    }
    let note = "";
    if "note" in args && type_of(args.note) == "string" {
        note = args.note;
    }
    let dept_id = "";
    if "deptId" in args && type_of(args.deptId) == "string" {
        dept_id = args.deptId;
    }
    let stored = kv.get("records");
    let records = resolve_records(stored, date_ms);
    let seq = 18 + records.len() + 1;
    let record = #{
        id: id.next().to_string(),
        code: "ZC-2026-" + seq.to_string(),
        name: name,
        person: person,
        asset_type: asset_type,
        date: date_ms,
        note: note,
        deptId: dept_id,
        status: "pending",
        urgent: false,
        canApprove: true
    };
    let next = [record];
    for item in records {
        next.push(item);
    }
    kv.set("records", next);
    log.info("asset_manage created " + record.code);
    record
}

fn approve(ctx, args) {
    let target_id = "";
    if "id" in args {
        target_id = args.id.to_string();
    }
    let decision = "approved";
    if "decision" in args && type_of(args.decision) == "string" {
        decision = args.decision;
    }
    if decision != "approved" && decision != "rejected" {
        return #{ ok: false, error: "invalid_decision" };
    }
    let stored = kv.get("records");
    let records = resolve_records(stored, time.now_ms());
    let updated = [];
    let found = false;
    let result = #{ ok: false };
    for record in records {
        if record.id.to_string() == target_id {
            record.status = decision;
            record.canApprove = decision == "pending";
            found = true;
            result = #{ ok: true, id: record.id, status: record.status };
        }
        updated.push(record);
    }
    if found {
        kv.set("records", updated);
        log.info("asset_manage decided " + target_id + " -> " + decision);
    }
    result
}

fn set_urgent(ctx, args) {
    let target_id = "";
    if "id" in args {
        target_id = args.id.to_string();
    }
    let urgent = false;
    if "urgent" in args && type_of(args.urgent) == "bool" {
        urgent = args.urgent;
    }
    let stored = kv.get("records");
    let records = resolve_records(stored, time.now_ms());
    let updated = [];
    let found = false;
    let result = #{ ok: false };
    for record in records {
        if record.id.to_string() == target_id {
            record["urgent"] = urgent;
            found = true;
            result = #{ ok: true, id: record.id, urgent: urgent };
        }
        updated.push(record);
    }
    if found {
        kv.set("records", updated);
        log.info("asset_manage urgent " + target_id + " -> " + urgent.to_string());
    }
    result
}
