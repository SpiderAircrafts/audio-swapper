//! UI のイベントループと tokio（core の実行環境）の橋渡し。
//!
//! core は tokio 上で外部ツールを起動するため、UI のイベントループ（Slint）では直接動かせない。
//! 処理は tokio のランタイムで実行し、通知と結果は UI 側の Future で受け取る。

use std::future::Future;

use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::task::{AbortHandle, JoinError};

/// 背景の処理から UI 側へ通知を送る手段。
pub type Notifier<E> = UnboundedSender<E>;

/// `job` を tokio のランタイムで実行し、その通知を `on_event` へ、結果を返り値の Future へ届ける。
///
/// 返り値の Future は UI のイベントループ上で待つ想定で、`on_event` もそこで呼ばれる。
/// Future を破棄すると `job` も中断する（キャンセル）。`job` が panic した場合は `Err` になる
pub fn run_in_background<E, T, F, Fut>(
    runtime: &Handle,
    job: F,
    mut on_event: impl FnMut(E),
) -> impl Future<Output = Result<T, JoinError>>
where
    E: Send + 'static,
    T: Send + 'static,
    F: FnOnce(Notifier<E>) -> Fut,
    Fut: Future<Output = T> + Send + 'static,
{
    let (notifier, mut events) = unbounded_channel();
    let task = runtime.spawn(job(notifier));
    let abort_on_drop = AbortOnDrop(task.abort_handle());
    async move {
        let _abort_on_drop = abort_on_drop;
        // 通知の送信側は job が終わると破棄されるため、受信が尽きた時点で job は終了している
        while let Some(event) = events.recv().await {
            on_event(event);
        }
        task.await
    }
}

/// 破棄時に背景の処理を中断する。
struct AbortOnDrop(AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn 背景の処理の通知を順に届け_結果を返す() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut events = Vec::new();

        let future = run_in_background(
            runtime.handle(),
            |notify| async move {
                for i in 1..=3 {
                    notify.send(i).unwrap();
                }
                "完了"
            },
            |e| events.push(e),
        );
        // UI のイベントループを模し、ランタイムとは別の実行器で待つ
        let result = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future);

        assert_eq!(result.unwrap(), "完了");
        assert_eq!(events, vec![1, 2, 3]);
    }

    /// 破棄されたことを通知する
    struct DropSignal(std::sync::mpsc::Sender<()>);

    impl Drop for DropSignal {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    #[test]
    fn 実行中にfutureを破棄すると背景の処理も中断する() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (dropped_tx, dropped_rx) = std::sync::mpsc::channel();

        let future = run_in_background(
            runtime.handle(),
            |_notify: Notifier<()>| async move {
                let _signal = DropSignal(dropped_tx);
                started_tx.send(()).unwrap();
                tokio::time::sleep(Duration::from_secs(3600)).await;
            },
            |_| {},
        );
        started_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("背景の処理が始まらない");
        drop(future);

        assert!(
            dropped_rx.recv_timeout(Duration::from_secs(5)).is_ok(),
            "背景の処理が中断されていない"
        );
    }
}
