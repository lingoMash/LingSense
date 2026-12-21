// 站内消息发送入口：基础参数检查并补齐默认级别后，交由平台 message.send 完成原子校验与落库。
// 仅当清单声明 permissions.message = true 时可用；发送者身份由 Host API 绑定当前调用者。

fn send(ctx, args) {
    if type_of(args) != "map" {
        throw "message_send args must be a map";
    }
    for key in args.keys() {
        if !(key == "recipients" || key == "title" || key == "content" || key == "level") {
            throw "message_send does not accept field `" + key + "`";
        }
    }

    if !("recipients" in args) {
        throw "message_send requires field `recipients`";
    }
    let recipients = args.recipients;
    let recipients_type = type_of(recipients);
    if recipients_type == "string" {
        if recipients != "all" {
            throw "message_send recipients must be \"all\" or an array of user id strings";
        }
    } else if recipients_type == "array" {
        if recipients.len() == 0 {
            throw "message_send recipients must contain at least one user id";
        }
        for item in recipients {
            if type_of(item) != "string" {
                throw "message_send recipients must contain user id strings";
            }
        }
    } else {
        throw "message_send recipients must be \"all\" or an array of user id strings";
    }

    if !("title" in args) {
        throw "message_send requires field `title`";
    }
    let title = args.title;
    if type_of(title) != "string" || title.trim() == "" {
        throw "message_send title must be a non-empty string";
    }

    if !("content" in args) {
        throw "message_send requires field `content`";
    }
    let content = args.content;
    if type_of(content) != "string" || content.trim() == "" {
        throw "message_send content must be a non-empty string";
    }

    let level = "info";
    if "level" in args {
        level = args.level;
    }
    if type_of(level) != "string" {
        throw "message_send level must be one of: info, success, warning, error";
    }

    message.send(#{
        recipients: recipients,
        title: title,
        content: content,
        level: level
    })
}
