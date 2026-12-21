//! 每连接发送队列：帧数与字节双上限，超限判定为慢消费者。

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::mpsc;

/// 待发送的服务端帧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutboundFrame {
    /// JSON 文本帧。
    Text(String),
    /// 心跳 Ping 帧。
    Ping(Vec<u8>),
}

impl OutboundFrame {
    /// 计入发送队列字节上限的载荷长度。
    fn payload_bytes(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Ping(payload) => payload.len(),
        }
    }
}

/// 入队失败：超过帧数或字节上限。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushError {
    /// 队列已满，应按慢消费者关闭连接。
    Full,
}

/// 发送队列写入端；克隆共享同一队列占用计数。
#[derive(Clone)]
pub struct OutboundSender {
    tx: mpsc::Sender<OutboundFrame>,
    queued_bytes: Arc<AtomicUsize>,
    max_bytes: usize,
}

/// 发送队列读取端。
pub struct OutboundReceiver {
    rx: mpsc::Receiver<OutboundFrame>,
    queued_bytes: Arc<AtomicUsize>,
}

/// 创建帧数上限为 `max_frames`、字节上限为 `max_bytes` 的发送队列。
pub fn channel(max_frames: usize, max_bytes: usize) -> (OutboundSender, OutboundReceiver) {
    let (tx, rx) = mpsc::channel(max_frames.max(1));
    let queued_bytes = Arc::new(AtomicUsize::new(0));
    (
        OutboundSender {
            tx,
            queued_bytes: queued_bytes.clone(),
            max_bytes: max_bytes.max(1),
        },
        OutboundReceiver { rx, queued_bytes },
    )
}

impl OutboundSender {
    /// 尝试入队；帧数或字节超限时返回 [`PushError::Full`]。
    pub fn try_push(&self, frame: OutboundFrame) -> Result<(), PushError> {
        let bytes = frame.payload_bytes();
        if !reserve_bytes(&self.queued_bytes, bytes, self.max_bytes) {
            return Err(PushError::Full);
        }
        match self.tx.try_send(frame) {
            Ok(()) => Ok(()),
            Err(_) => {
                self.queued_bytes.fetch_sub(bytes, Ordering::AcqRel);
                Err(PushError::Full)
            }
        }
    }

    /// 尝试入队文本帧。
    pub fn try_push_text(&self, text: String) -> Result<(), PushError> {
        self.try_push(OutboundFrame::Text(text))
    }
}

impl OutboundReceiver {
    /// 等待下一帧；队列关闭后返回 `None`。
    pub async fn recv(&mut self) -> Option<OutboundFrame> {
        let frame = self.rx.recv().await?;
        self.queued_bytes
            .fetch_sub(frame.payload_bytes(), Ordering::AcqRel);
        Some(frame)
    }

    /// 非阻塞取出一帧（测试与排空使用）。
    #[cfg(test)]
    pub fn try_recv(&mut self) -> Result<OutboundFrame, mpsc::error::TryRecvError> {
        let frame = self.rx.try_recv()?;
        self.queued_bytes
            .fetch_sub(frame.payload_bytes(), Ordering::AcqRel);
        Ok(frame)
    }
}

/// 原子预留字节额度；超过上限时不修改计数。
fn reserve_bytes(counter: &AtomicUsize, bytes: usize, max_bytes: usize) -> bool {
    let mut current = counter.load(Ordering::Relaxed);
    loop {
        let Some(next) = current.checked_add(bytes) else {
            return false;
        };
        if next > max_bytes {
            return false;
        }
        match counter.compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(actual) => current = actual,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_frame_limit() {
        let (sender, _receiver) = channel(256, 1024 * 1024);
        for index in 0..256 {
            assert!(
                sender.try_push_text(format!("frame-{index}")).is_ok(),
                "第 {index} 帧应允许入队"
            );
        }
        assert_eq!(
            sender.try_push_text("overflow".to_owned()),
            Err(PushError::Full),
            "第 257 帧应判定慢消费者"
        );
    }

    #[tokio::test]
    async fn enforces_byte_limit_and_restores_capacity() {
        let (sender, mut receiver) = channel(10, 100);
        assert!(sender.try_push_text("a".repeat(60)).is_ok());
        assert_eq!(
            sender.try_push_text("b".repeat(41)),
            Err(PushError::Full),
            "超过字节上限应拒绝"
        );
        assert!(
            sender.try_push_text("c".repeat(40)).is_ok(),
            "总字节恰好等于上限应允许"
        );
        // 取出首帧后释放 60 字节额度。
        let first = receiver.recv().await.expect("队列应非空");
        assert_eq!(first, OutboundFrame::Text("a".repeat(60)));
        assert!(sender.try_push_text("d".repeat(60)).is_ok());
        assert_eq!(
            sender.try_push_text("e".to_owned()),
            Err(PushError::Full),
            "释放后仍不得超过字节上限"
        );
        assert!(matches!(receiver.try_recv(), Ok(OutboundFrame::Text(_))));
    }

    #[tokio::test]
    async fn ping_frames_count_toward_frame_limit() {
        let (sender, mut receiver) = channel(1, 1024);
        assert!(sender.try_push(OutboundFrame::Ping(Vec::new())).is_ok());
        assert_eq!(sender.try_push_text("x".to_owned()), Err(PushError::Full));
        assert_eq!(receiver.recv().await, Some(OutboundFrame::Ping(Vec::new())));
        assert!(sender.try_push_text("x".to_owned()).is_ok());
    }
}
