//! 鍵の解決。
//!
//! 鍵の取得の手順は Now Playing（姉妹ツール）と共通で、そちらで実 DB のコピーを使って確かめた。
//!
//! 解決順：キャッシュ -> options.json -> keySources の URL -> 手動入力。
//! 検証（verify）に成功した鍵だけを返す。鍵はログ・エラー・Debug 出力に出さない
//! （鍵を持つ型には Debug を付けない）。
//!
//! Python 版との違い：検証の関数は `new` ではなく `resolve` の引数で受ける。

use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

use super::key_sources::is_key_format;
// 状態は短い間だけロックする（検証や取得の間は持たない）。毒化しても中身は使える。
use crate::sync::lock;

/// options / URL の再取得の既定の間隔（10 分）
const DEFAULT_URL_RETRY_INTERVAL_MS: i64 = 10 * 60 * 1000;

/// 鍵をどこから得たか。画面には as_str の文字列で渡す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Cache,
    Options,
    Url,
    Manual,
    PlainDev,
}

impl KeySource {
    pub fn as_str(self) -> &'static str {
        match self {
            KeySource::Cache => "cache",
            KeySource::Options => "options",
            KeySource::Url => "url",
            KeySource::Manual => "manual",
            KeySource::PlainDev => "plain-dev",
        }
    }
}

/// 検証の結果。Python 版の "ok" / "wrong_key" / "unavailable"。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyResult {
    Ok,
    WrongKey,
    /// 判断できない（DB が開けない、など）。そこで解決を打ち切る
    Unavailable,
}

/// 鍵を返せなかった理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveFailure {
    /// どの候補でも DB を開けなかった（鍵が無い）
    NotFound,
    /// 検証が Unavailable で、鍵が合っているかを判断できなかった（DB を読めない）
    Unavailable,
}

/// 検証に通った鍵。Debug は実装しない。
#[derive(Clone)]
pub struct ResolvedKey {
    pub key: String,
    pub source: KeySource,
}

type OptionCandidates = Box<dyn Fn() -> Vec<String> + Send + Sync>;
type FetchUrlCandidates = Box<dyn Fn(&str) -> Vec<String> + Send + Sync>;
type Clock = Box<dyn Fn() -> i64 + Send + Sync>;

struct State {
    cached: Option<String>,
    cached_rejected: bool,
    /// この時刻（now()）になるまで options / URL を再取得しない。None は未スロットル
    next_round_at: Option<i64>,
}

/// resolve / invalidate / set_cached_key は 1 つのスレッドから呼ぶ想定。
///
/// submit_manual_key だけは別のスレッドから呼べる。
pub struct KeyResolver {
    option_candidates: OptionCandidates,
    fetch_url_candidates: FetchUrlCandidates,
    key_sources: Vec<String>,
    now: Clock,
    url_retry_interval_ms: Option<i64>,
    state: Mutex<State>,
    pending_manual: Mutex<Option<String>>,
}

impl KeyResolver {
    pub fn new(
        option_candidates: OptionCandidates,
        fetch_url_candidates: FetchUrlCandidates,
        key_sources: Vec<String>,
        now: Clock,
        url_retry_interval_ms: Option<i64>,
    ) -> Self {
        KeyResolver {
            option_candidates,
            fetch_url_candidates,
            key_sources,
            now,
            url_retry_interval_ms,
            state: Mutex::new(State {
                cached: None,
                cached_rejected: false,
                next_round_at: None,
            }),
            pending_manual: Mutex::new(None),
        }
    }

    pub fn set_cached_key(&self, key: Option<&str>) {
        let mut state = lock(&self.state);
        state.cached = key.map(str::to_string);
        state.cached_rejected = false;
    }

    pub fn submit_manual_key(&self, key: &str) {
        *lock(&self.pending_manual) = Some(key.to_string());
    }

    /// 解決済みの鍵とキャッシュを破棄し、次回を options 取得からやり直す。
    pub fn invalidate(&self) {
        let mut state = lock(&self.state);
        state.cached = None;
        state.cached_rejected = false;
        state.next_round_at = None;
    }

    /// 待ち（スロットル）だけを外し、次回は options / URL をすぐ試す。キャッシュはそのまま。
    /// 人が読み直したとき（F5）に呼ぶ。オフラインで失敗したあと、つないですぐ試せるようにするため
    pub fn allow_retry_now(&self) {
        lock(&self.state).next_round_at = None;
    }

    pub fn resolve(&self, verify: &dyn Fn(&str) -> VerifyResult) -> Option<ResolvedKey> {
        self.try_resolve(verify).ok()
    }

    /// resolve と同じだが、鍵を返せなかったときに理由（鍵が無い／判断できない）を返す。
    pub fn try_resolve(
        &self,
        verify: &dyn Fn(&str) -> VerifyResult,
    ) -> Result<ResolvedKey, ResolveFailure> {
        let mut seen: HashSet<String> = HashSet::new();

        // 1. キャッシュ
        let (cached, rejected) = {
            let state = lock(&self.state);
            (state.cached.clone(), state.cached_rejected)
        };
        if let Some(cached) = cached.filter(|key| !key.is_empty()) {
            if !rejected {
                seen.insert(cached.clone());
                match verify(&cached) {
                    VerifyResult::Ok => {
                        return Ok(ResolvedKey {
                            key: cached,
                            source: KeySource::Cache,
                        })
                    }
                    VerifyResult::Unavailable => return Err(ResolveFailure::Unavailable),
                    VerifyResult::WrongKey => lock(&self.state).cached_rejected = true,
                }
            }
        }

        // 2・3. options / URL（スロットル中は飛ばす）
        let next_round_at = lock(&self.state).next_round_at;
        if next_round_at.is_none_or(|at| (self.now)() >= at) {
            let started_at = (self.now)();
            let interval = self
                .url_retry_interval_ms
                .unwrap_or(DEFAULT_URL_RETRY_INTERVAL_MS);

            // 戻り値：(見つかった鍵, 判断不能で中断するか)
            let mut try_candidate =
                |key: String, source: KeySource| -> (Option<ResolvedKey>, bool) {
                    if !is_key_format(&key) || seen.contains(&key) {
                        return (None, false);
                    }
                    seen.insert(key.clone());
                    match verify(&key) {
                        VerifyResult::Ok => (Some(ResolvedKey { key, source }), false),
                        VerifyResult::Unavailable => (None, true),
                        VerifyResult::WrongKey => (None, false),
                    }
                };

            let options =
                catch_unwind(AssertUnwindSafe(|| (self.option_candidates)())).unwrap_or_default();
            for key in options {
                let (hit, blocked) = try_candidate(key, KeySource::Options);
                if let Some(hit) = hit {
                    return Ok(self.accept(hit));
                }
                if blocked {
                    return Err(ResolveFailure::Unavailable);
                }
            }

            for url in &self.key_sources {
                let candidates =
                    catch_unwind(AssertUnwindSafe(|| (self.fetch_url_candidates)(url)))
                        .unwrap_or_default();
                for key in candidates {
                    let (hit, blocked) = try_candidate(key, KeySource::Url);
                    if let Some(hit) = hit {
                        return Ok(self.accept(hit));
                    }
                    if blocked {
                        return Err(ResolveFailure::Unavailable);
                    }
                }
            }
            // 検証に通る鍵が無かったラウンドのみスロットルを開始する
            lock(&self.state).next_round_at = Some(started_at + interval);
        }

        // 4. 手動入力（スロットルの影響を受けない）
        let manual = lock(&self.pending_manual).clone();
        if let Some(manual) = manual {
            if !is_key_format(&manual) {
                self.clear_manual(&manual);
            } else {
                let result = verify(&manual);
                if result == VerifyResult::Unavailable {
                    return Err(ResolveFailure::Unavailable);
                }
                self.clear_manual(&manual);
                if result == VerifyResult::Ok {
                    return Ok(self.accept(ResolvedKey {
                        key: manual,
                        source: KeySource::Manual,
                    }));
                }
            }
        }
        Err(ResolveFailure::NotFound)
    }

    /// 検証した鍵を破棄する。検証中に別の鍵が入っていたら残す。
    fn clear_manual(&self, key: &str) {
        let mut pending = lock(&self.pending_manual);
        if pending.as_deref() == Some(key) {
            *pending = None;
        }
    }

    fn accept(&self, resolved: ResolvedKey) -> ResolvedKey {
        let mut state = lock(&self.state);
        state.cached = Some(resolved.key.clone());
        state.cached_rejected = false;
        resolved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
    use std::sync::Arc;

    /// 64 桁の 16 進の鍵（試験用）。リテラルは書かず、1 文字を並べて作る
    fn k(c: char) -> String {
        c.to_string().repeat(64)
    }

    /// 取得関数と時計と検証の結果を、試験から操作できるようにしたもの。
    struct Rig {
        options: Arc<Mutex<Vec<String>>>,
        option_calls: Arc<AtomicUsize>,
        urls: Arc<Mutex<HashMap<String, Vec<String>>>>,
        fetched: Arc<Mutex<Vec<String>>>,
        clock: Arc<AtomicI64>,
        verdicts: Arc<Mutex<HashMap<String, VerifyResult>>>,
        verified: Arc<Mutex<Vec<String>>>,
        resolver: KeyResolver,
    }

    impl Rig {
        fn new(sources: &[&str], interval: Option<i64>) -> Rig {
            let options: Arc<Mutex<Vec<String>>> = Arc::default();
            let option_calls = Arc::new(AtomicUsize::new(0));
            let urls: Arc<Mutex<HashMap<String, Vec<String>>>> = Arc::default();
            let fetched: Arc<Mutex<Vec<String>>> = Arc::default();
            let clock = Arc::new(AtomicI64::new(1_000));
            let resolver = KeyResolver::new(
                {
                    let (options, calls) = (options.clone(), option_calls.clone());
                    Box::new(move || {
                        calls.fetch_add(1, Ordering::SeqCst);
                        options.lock().unwrap().clone()
                    })
                },
                {
                    let (urls, fetched) = (urls.clone(), fetched.clone());
                    Box::new(move |url| {
                        fetched.lock().unwrap().push(url.to_string());
                        urls.lock().unwrap().get(url).cloned().unwrap_or_default()
                    })
                },
                sources.iter().map(|s| s.to_string()).collect(),
                {
                    let clock = clock.clone();
                    Box::new(move || clock.load(Ordering::SeqCst))
                },
                interval,
            );
            Rig {
                options,
                option_calls,
                urls,
                fetched,
                clock,
                verdicts: Arc::default(),
                verified: Arc::default(),
                resolver,
            }
        }

        fn set_verdict(&self, key: &str, verdict: VerifyResult) {
            self.verdicts
                .lock()
                .unwrap()
                .insert(key.to_string(), verdict);
        }

        fn resolve(&self) -> Option<ResolvedKey> {
            self.resolver.resolve(&|key| {
                self.verified.lock().unwrap().push(key.to_string());
                self.verdicts
                    .lock()
                    .unwrap()
                    .get(key)
                    .copied()
                    .unwrap_or(VerifyResult::WrongKey)
            })
        }

        fn verified(&self) -> Vec<String> {
            self.verified.lock().unwrap().clone()
        }

        fn reset_counts(&self) {
            self.verified.lock().unwrap().clear();
            self.fetched.lock().unwrap().clear();
            self.option_calls.store(0, Ordering::SeqCst);
        }
    }

    fn pair(resolved: Option<ResolvedKey>) -> Option<(String, &'static str)> {
        resolved.map(|r| (r.key, r.source.as_str()))
    }

    #[test]
    fn key_source_names() {
        assert_eq!(KeySource::Cache.as_str(), "cache");
        assert_eq!(KeySource::Options.as_str(), "options");
        assert_eq!(KeySource::Url.as_str(), "url");
        assert_eq!(KeySource::Manual.as_str(), "manual");
        assert_eq!(KeySource::PlainDev.as_str(), "plain-dev");
    }

    #[test]
    fn resolver_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<KeyResolver>();
    }

    #[test]
    fn cached_key_is_used_first() {
        let rig = Rig::new(&["u1"], None);
        rig.resolver.set_cached_key(Some(&k('a')));
        rig.set_verdict(&k('a'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('a'), "cache")));
        // options も URL も使わない
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 0);
        assert!(rig.fetched.lock().unwrap().is_empty());
        assert_eq!(rig.verified(), vec![k('a')]);
    }

    #[test]
    fn unavailable_cache_stops_immediately() {
        let rig = Rig::new(&["u1"], None);
        rig.resolver.set_cached_key(Some(&k('a')));
        rig.set_verdict(&k('a'), VerifyResult::Unavailable);
        *rig.options.lock().unwrap() = vec![k('b')];
        rig.resolver.submit_manual_key(&k('c'));
        assert!(rig.resolve().is_none());
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 0);
        assert_eq!(rig.verified(), vec![k('a')]);
        // 手入力の鍵は残る
        rig.set_verdict(&k('a'), VerifyResult::WrongKey);
        rig.set_verdict(&k('c'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('c'), "manual")));
    }

    #[test]
    fn wrong_cache_is_not_checked_again_until_reset() {
        let rig = Rig::new(&[], None);
        rig.resolver.set_cached_key(Some(&k('a')));
        assert!(rig.resolve().is_none());
        assert_eq!(rig.verified(), vec![k('a')]);
        rig.reset_counts();
        // 次の呼び出し（スロットル中）ではキャッシュを検証しない
        assert!(rig.resolve().is_none());
        assert!(rig.verified().is_empty());
        // set_cached_key で却下の印が消える
        rig.resolver.set_cached_key(Some(&k('a')));
        rig.set_verdict(&k('a'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('a'), "cache")));
    }

    #[test]
    fn empty_cached_key_is_ignored() {
        let rig = Rig::new(&[], None);
        rig.resolver.set_cached_key(Some(""));
        assert!(rig.resolve().is_none());
        assert!(rig.verified().is_empty());
    }

    #[test]
    fn options_then_urls_in_order() {
        let rig = Rig::new(&["u1", "u2", "u3"], None);
        // 形式が違う候補は検証しない。重複は 1 回だけ検証する
        *rig.options.lock().unwrap() = vec!["short".to_string(), k('b'), k('b'), k('c')];
        rig.urls
            .lock()
            .unwrap()
            .insert("u1".to_string(), vec![k('c'), k('d')]);
        rig.urls
            .lock()
            .unwrap()
            .insert("u2".to_string(), vec![k('e')]);
        rig.set_verdict(&k('e'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('e'), "url")));
        assert_eq!(rig.verified(), vec![k('b'), k('c'), k('d'), k('e')]);
        // 当たった URL の後ろは取得しない
        assert_eq!(*rig.fetched.lock().unwrap(), vec!["u1", "u2"]);
        // 当たった鍵はキャッシュになる
        rig.reset_counts();
        assert_eq!(pair(rig.resolve()), Some((k('e'), "cache")));
        assert_eq!(rig.verified(), vec![k('e')]);
    }

    #[test]
    fn options_hit_wins_over_urls() {
        let rig = Rig::new(&["u1"], None);
        *rig.options.lock().unwrap() = vec![k('b')];
        rig.urls
            .lock()
            .unwrap()
            .insert("u1".to_string(), vec![k('c')]);
        rig.set_verdict(&k('b'), VerifyResult::Ok);
        rig.set_verdict(&k('c'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('b'), "options")));
        assert!(rig.fetched.lock().unwrap().is_empty());
    }

    #[test]
    fn cached_key_is_not_verified_twice_in_one_round() {
        let rig = Rig::new(&[], None);
        rig.resolver.set_cached_key(Some(&k('a')));
        *rig.options.lock().unwrap() = vec![k('a'), k('b')];
        rig.set_verdict(&k('b'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('b'), "options")));
        assert_eq!(rig.verified(), vec![k('a'), k('b')]);
    }

    #[test]
    fn unavailable_in_options_stops_without_throttle() {
        let rig = Rig::new(&["u1"], None);
        *rig.options.lock().unwrap() = vec![k('b'), k('c')];
        rig.set_verdict(&k('b'), VerifyResult::Unavailable);
        assert!(rig.resolve().is_none());
        assert_eq!(rig.verified(), vec![k('b')]);
        assert!(rig.fetched.lock().unwrap().is_empty());
        // スロットルを始めていないので、すぐ次の呼び出しでも options を取り直す
        rig.reset_counts();
        rig.set_verdict(&k('b'), VerifyResult::WrongKey);
        rig.set_verdict(&k('c'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('c'), "options")));
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn unavailable_in_url_stops_without_throttle() {
        let rig = Rig::new(&["u1", "u2"], None);
        rig.urls
            .lock()
            .unwrap()
            .insert("u1".to_string(), vec![k('b')]);
        rig.urls
            .lock()
            .unwrap()
            .insert("u2".to_string(), vec![k('c')]);
        rig.set_verdict(&k('b'), VerifyResult::Unavailable);
        assert!(rig.resolve().is_none());
        assert_eq!(*rig.fetched.lock().unwrap(), vec!["u1"]);
        rig.reset_counts();
        assert!(rig.resolve().is_none());
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn no_hit_round_starts_throttle() {
        // 既定の間隔は 10 分
        let rig = Rig::new(&["u1"], None);
        *rig.options.lock().unwrap() = vec![k('b')];
        rig.urls
            .lock()
            .unwrap()
            .insert("u1".to_string(), vec![k('c')]);
        assert!(rig.resolve().is_none());
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 1);
        assert_eq!(rig.fetched.lock().unwrap().len(), 1);
        rig.reset_counts();

        // 10 分未満は何も取らず、検証もしない
        rig.clock
            .store(1_000 + 10 * 60 * 1000 - 1, Ordering::SeqCst);
        assert!(rig.resolve().is_none());
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 0);
        assert!(rig.fetched.lock().unwrap().is_empty());
        assert!(rig.verified().is_empty());

        // ちょうど 10 分で再開する（開始時刻から数える）
        rig.clock.store(1_000 + 10 * 60 * 1000, Ordering::SeqCst);
        rig.set_verdict(&k('c'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('c'), "url")));
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn custom_interval() {
        let rig = Rig::new(&[], Some(500));
        assert!(rig.resolve().is_none());
        rig.reset_counts();
        rig.clock.store(1_499, Ordering::SeqCst);
        assert!(rig.resolve().is_none());
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 0);
        rig.clock.store(1_500, Ordering::SeqCst);
        assert!(rig.resolve().is_none());
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn invalidate_resets_cache_and_throttle() {
        let rig = Rig::new(&[], None);
        rig.resolver.set_cached_key(Some(&k('a')));
        rig.set_verdict(&k('a'), VerifyResult::Ok);
        assert!(rig.resolve().is_some());
        // 当たりなしのラウンドでスロットルを始める
        rig.resolver.invalidate();
        rig.set_verdict(&k('a'), VerifyResult::WrongKey);
        assert!(rig.resolve().is_none());
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 1);
        assert!(rig.resolve().is_none());
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 1);
        // invalidate の後は、キャッシュを検証せず、すぐ options から取り直す
        rig.resolver.invalidate();
        rig.reset_counts();
        *rig.options.lock().unwrap() = vec![k('b')];
        rig.set_verdict(&k('b'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('b'), "options")));
        assert_eq!(rig.verified(), vec![k('b')]);
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn allow_retry_now_skips_only_the_throttle() {
        let rig = Rig::new(&[], None);
        // 当たりなしのラウンドでスロットルを始める
        assert!(rig.resolve().is_none());
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 1);
        assert!(rig.resolve().is_none());
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 1);
        // 外したあとは、待ちの間でもすぐ 1 回試す
        rig.resolver.allow_retry_now();
        *rig.options.lock().unwrap() = vec![k('b')];
        rig.set_verdict(&k('b'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('b'), "options")));
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn candidate_source_panics_are_treated_as_empty() {
        let resolver = KeyResolver::new(
            Box::new(|| panic!("options failed")),
            Box::new(|_| panic!("fetch failed")),
            vec!["u1".to_string()],
            Box::new(|| 0),
            None,
        );
        resolver.submit_manual_key(&k('9'));
        let found = resolver.resolve(&|key| {
            if key == k('9') {
                VerifyResult::Ok
            } else {
                VerifyResult::WrongKey
            }
        });
        assert_eq!(pair(found), Some((k('9'), "manual")));
    }

    #[test]
    fn manual_key_ignores_throttle() {
        let rig = Rig::new(&[], None);
        assert!(rig.resolve().is_none());
        rig.reset_counts();
        // スロットル中でも手入力は検証される
        rig.resolver.submit_manual_key(&k('9'));
        rig.set_verdict(&k('9'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('9'), "manual")));
        assert_eq!(rig.option_calls.load(Ordering::SeqCst), 0);
        // 受け入れた鍵はキャッシュになり、手入力は消えている
        rig.reset_counts();
        assert_eq!(pair(rig.resolve()), Some((k('9'), "cache")));
        assert_eq!(rig.verified(), vec![k('9')]);
    }

    #[test]
    fn manual_key_failure_modes() {
        let rig = Rig::new(&[], None);
        // 形式が違う手入力は、検証せずに消す
        rig.resolver.submit_manual_key("not-a-key");
        assert!(rig.resolve().is_none());
        assert!(rig.verified().is_empty());
        assert!(rig.resolve().is_none());
        assert!(rig.verified().is_empty());
        // 違う鍵は 1 回だけ検証して消す
        rig.resolver.submit_manual_key(&k('9'));
        assert!(rig.resolve().is_none());
        assert!(rig.resolve().is_none());
        assert_eq!(rig.verified(), vec![k('9')]);
        // 判断不能なら打ち切り、鍵は残す
        rig.reset_counts();
        rig.resolver.submit_manual_key(&k('8'));
        rig.set_verdict(&k('8'), VerifyResult::Unavailable);
        assert!(rig.resolve().is_none());
        assert!(rig.resolve().is_none());
        assert_eq!(rig.verified(), vec![k('8'), k('8')]);
        rig.set_verdict(&k('8'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('8'), "manual")));
    }

    #[test]
    fn manual_key_is_verified_even_if_already_tried() {
        let rig = Rig::new(&[], None);
        *rig.options.lock().unwrap() = vec![k('b')];
        rig.resolver.submit_manual_key(&k('b'));
        assert!(rig.resolve().is_none());
        // options で 1 回、手入力で 1 回
        assert_eq!(rig.verified(), vec![k('b'), k('b')]);
    }

    #[test]
    fn newer_manual_key_survives_verification() {
        let rig = Rig::new(&[], None);
        rig.resolver.submit_manual_key(&k('9'));
        let found = rig.resolver.resolve(&|key| {
            // 検証中に別の手入力が入る
            if key == k('9') {
                rig.resolver.submit_manual_key(&k('8'));
            }
            VerifyResult::WrongKey
        });
        assert!(found.is_none());
        rig.set_verdict(&k('8'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('8'), "manual")));
    }

    #[test]
    fn manual_key_can_be_submitted_from_another_thread() {
        let rig = Rig::new(&[], None);
        std::thread::scope(|scope| {
            scope.spawn(|| rig.resolver.submit_manual_key(&k('9')));
        });
        rig.set_verdict(&k('9'), VerifyResult::Ok);
        assert_eq!(pair(rig.resolve()), Some((k('9'), "manual")));
    }

    #[test]
    fn try_resolve_tells_unavailable_from_not_found() {
        let verdict = |rig: &Rig| {
            rig.resolver
                .try_resolve(&|key| {
                    rig.verdicts
                        .lock()
                        .unwrap()
                        .get(key)
                        .copied()
                        .unwrap_or(VerifyResult::WrongKey)
                })
                .err()
        };
        // 候補が無い、またはどれも違う鍵：鍵が無い
        let rig = Rig::new(&[], None);
        assert_eq!(verdict(&rig), Some(ResolveFailure::NotFound));
        let rig = Rig::new(&[], None);
        *rig.options.lock().unwrap() = vec![k('b')];
        assert_eq!(verdict(&rig), Some(ResolveFailure::NotFound));
        // キャッシュ、options、URL、手入力のどこで判断できなくても Unavailable
        let rig = Rig::new(&[], None);
        rig.resolver.set_cached_key(Some(&k('a')));
        rig.set_verdict(&k('a'), VerifyResult::Unavailable);
        assert_eq!(verdict(&rig), Some(ResolveFailure::Unavailable));
        let rig = Rig::new(&[], None);
        *rig.options.lock().unwrap() = vec![k('b')];
        rig.set_verdict(&k('b'), VerifyResult::Unavailable);
        assert_eq!(verdict(&rig), Some(ResolveFailure::Unavailable));
        let rig = Rig::new(&["u1"], None);
        rig.urls
            .lock()
            .unwrap()
            .insert("u1".to_string(), vec![k('c')]);
        rig.set_verdict(&k('c'), VerifyResult::Unavailable);
        assert_eq!(verdict(&rig), Some(ResolveFailure::Unavailable));
        let rig = Rig::new(&[], None);
        rig.resolver.submit_manual_key(&k('d'));
        rig.set_verdict(&k('d'), VerifyResult::Unavailable);
        assert_eq!(verdict(&rig), Some(ResolveFailure::Unavailable));
        // 見つかれば Ok
        let rig = Rig::new(&[], None);
        *rig.options.lock().unwrap() = vec![k('e')];
        rig.set_verdict(&k('e'), VerifyResult::Ok);
        assert_eq!(verdict(&rig), None);
    }
}
