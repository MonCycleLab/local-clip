//! `sync::decide` (v0.5.0 plan §4.5, M3): receive or send after a phone's
//! foreground pull. A pure function of metadata, shared by both phone apps.

use serde::{Deserialize, Serialize};

use crate::protocol::DeviceId;

/// The phone clipboard's change marker: iPhone `changeCount`, Android
/// `ClipDescription` timestamp.
pub type LocalMarker = i64;

/// Android copy times further ahead of `now_ms` than this are not trusted
/// (plan §4.5).
pub const COPY_TIME_FUTURE_SLACK_MS: u64 = 5_000;
/// Both sides changed and both copy times are known: closer than this asks
/// the user instead of picking (plan §4.5 rule 8).
pub const ASK_WITHIN_MS: u64 = 2_000;

/// A clip's identity: source device, its instance and its sequence number.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ClipVersion {
    pub source: DeviceId,
    #[serde(default)]
    pub source_instance: String,
    pub source_seq: u64,
}

/// What the phone has handled so far (persisted, plan §6.5 / §7.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncState {
    /// Marker of the last local clipboard state that was handled.
    pub local_marker_handled: LocalMarker,
    /// The last version applied to or sent from this phone.
    #[serde(default)]
    pub remote_applied: Option<ClipVersion>,
    /// Marker when the phone joined the group (M11); never changes after.
    #[serde(default)]
    pub joined_marker: Option<LocalMarker>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    Sensitive,
    NotSensitive,
    /// Classification failed: treated as sensitive.
    Unknown,
}

impl Sensitivity {
    pub fn sendable(self) -> bool {
        self == Sensitivity::NotSensitive
    }
}

/// The phone clipboard as seen in this round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Local {
    /// Marker unchanged; content not read.
    Unchanged,
    Changed {
        version_hint: LocalMarker,
        hash: String,
        sensitivity: Sensitivity,
        /// Android only, wall clock ms; `None` on iPhone.
        #[serde(default)]
        copied_at_ms: Option<u64>,
    },
    /// iPhone: there is content but reading it was refused.
    Unreadable { marker: LocalMarker },
    /// Empty or unsupported format.
    Unsupported { marker: LocalMarker },
}

/// A remote clip that could be applied: a foreground pull answer, or a live
/// `ClipUpdate` buffered during the round (plan §5.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteCandidate {
    /// Device that offered it (fetch from there).
    pub from: DeviceId,
    pub version: ClipVersion,
    pub content_hash: String,
    /// Original copy time on this phone's wall clock (pull: the candidate's
    /// `copied_at_ms`; live: receive time). `None` if unknown.
    #[serde(default)]
    pub copied_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecideInput {
    pub state: SyncState,
    pub local: Local,
    /// Foreground pull answers that named a clip.
    #[serde(default)]
    pub remote: Vec<RemoteCandidate>,
    /// Live clips buffered during this round.
    #[serde(default)]
    pub live: Vec<RemoteCandidate>,
    /// Peers online at the end of the pull.
    pub online_peers: usize,
    pub now_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    /// Nothing to do. `adopt`: the remote clip equals the phone's new
    /// content; record it as applied (no write, no send).
    UpToDate {
        #[serde(default)]
        adopt: Option<ClipVersion>,
    },
    /// Capsule: received.
    ApplyRemote { remote: RemoteCandidate },
    /// Capsule: sent to N.
    SendLocal,
    /// Capsule: sensitive content skipped, with a Send button.
    SkipSensitive,
    /// Two-way choice. `local_sendable` false: "keep the phone's" (nothing
    /// sent) instead of "send the phone's".
    AskUser { remote: RemoteCandidate, local_sendable: bool },
    /// No peer online: unavailable; a local change waits for the next round.
    NoPeers,
}

/// Newest candidate by copy time; candidates without a time rank below any
/// with one. Ties go to the later entry (live clips are listed last).
fn newest<'a>(input: &'a DecideInput) -> Option<&'a RemoteCandidate> {
    input
        .remote
        .iter()
        .chain(input.live.iter())
        .max_by_key(|c| (c.copied_at_ms.is_some(), c.copied_at_ms.unwrap_or(0)))
}

/// Plan §4.5, rules in order (0 = no peer online, before everything else).
pub fn decide(input: &DecideInput) -> Decision {
    let state = &input.state;
    // 0. No peer online: unavailable, whatever changed.
    if input.online_peers == 0 {
        return Decision::NoPeers;
    }
    // 1. The newest remote candidate.
    let best = newest(input);
    // 2. Remote changed: a version not applied yet. By version, not by time,
    //    so a round without result doesn't hide a late copy for ever.
    let remote_changed = best.filter(|c| state.remote_applied.as_ref() != Some(&c.version));
    // 3–4. Local changed, unless the clipboard hasn't moved since joining.
    let before_join = |m: LocalMarker| state.joined_marker == Some(m);
    let local_changed = match &input.local {
        Local::Changed { version_hint, .. } => !before_join(*version_hint),
        _ => false,
    };
    // 9 (part): unreadable new content on the phone.
    let unreadable_new = match &input.local {
        Local::Unreadable { marker } => *marker != state.local_marker_handled && !before_join(*marker),
        _ => false,
    };

    let send_or_skip = |s: Sensitivity| if s.sendable() { Decision::SendLocal } else { Decision::SkipSensitive };

    match (remote_changed, local_changed) {
        // 5. Neither changed (an unreadable phone change alone: receive only).
        (None, false) => Decision::UpToDate { adopt: None },
        // 6 / 9. Only the remote changed.
        (Some(r), false) => {
            if unreadable_new {
                Decision::AskUser { remote: r.clone(), local_sendable: false }
            } else {
                Decision::ApplyRemote { remote: r.clone() }
            }
        }
        // 7. Only the phone changed.
        (None, true) => {
            let Local::Changed { sensitivity, .. } = &input.local else { unreachable!() };
            send_or_skip(*sensitivity)
        }
        // 8. Both changed.
        (Some(r), true) => {
            let Local::Changed { hash, sensitivity, copied_at_ms, .. } = &input.local else { unreachable!() };
            if *hash == r.content_hash {
                return Decision::UpToDate { adopt: Some(r.version.clone()) };
            }
            let local_time = copied_at_ms.filter(|t| *t <= input.now_ms.saturating_add(COPY_TIME_FUTURE_SLACK_MS));
            if let (Some(lt), Some(rt)) = (local_time, r.copied_at_ms) {
                if lt.abs_diff(rt) > ASK_WITHIN_MS {
                    return if lt > rt { send_or_skip(*sensitivity) } else { Decision::ApplyRemote { remote: r.clone() } };
                }
            }
            Decision::AskUser { remote: r.clone(), local_sendable: sensitivity.sendable() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_000_000;
    const HANDLED: LocalMarker = 10;
    const JOINED: LocalMarker = 5;

    fn ver(seq: u64) -> ClipVersion {
        ClipVersion { source: "mac".into(), source_instance: "i1".into(), source_seq: seq }
    }

    fn cand(seq: u64, hash: &str, t: Option<u64>) -> RemoteCandidate {
        RemoteCandidate { from: "mac".into(), version: ver(seq), content_hash: hash.into(), copied_at_ms: t }
    }

    fn changed(marker: LocalMarker, hash: &str, s: Sensitivity, t: Option<u64>) -> Local {
        Local::Changed { version_hint: marker, hash: hash.into(), sensitivity: s, copied_at_ms: t }
    }

    fn input(local: Local, remote: Vec<RemoteCandidate>, live: Vec<RemoteCandidate>) -> DecideInput {
        DecideInput {
            state: SyncState { local_marker_handled: HANDLED, remote_applied: Some(ver(1)), joined_marker: Some(JOINED) },
            local,
            remote,
            live,
            online_peers: 1,
            now_ms: NOW,
        }
    }

    use Sensitivity::{NotSensitive as Plain, Sensitive, Unknown};

    fn apply(seq: u64, hash: &str, t: Option<u64>) -> Decision {
        Decision::ApplyRemote { remote: cand(seq, hash, t) }
    }

    fn ask(seq: u64, hash: &str, t: Option<u64>, sendable: bool) -> Decision {
        Decision::AskUser { remote: cand(seq, hash, t), local_sendable: sendable }
    }

    const UP: Decision = Decision::UpToDate { adopt: None };

    /// The table: (name, input, expected).
    fn table() -> Vec<(&'static str, DecideInput, Decision)> {
        let l = |t| changed(11, "L", Plain, t);
        vec![
            // Rule 0 (no peers) wins over everything.
            ("no peers, nothing changed", DecideInput { online_peers: 0, ..input(Local::Unchanged, vec![], vec![]) }, Decision::NoPeers),
            ("no peers, local changed", DecideInput { online_peers: 0, ..input(l(None), vec![], vec![]) }, Decision::NoPeers),
            ("no peers, remote new", DecideInput { online_peers: 0, ..input(Local::Unchanged, vec![cand(2, "R", None)], vec![]) }, Decision::NoPeers),
            // Neither changed.
            ("unchanged, no remote", input(Local::Unchanged, vec![], vec![]), UP),
            ("unchanged, remote already applied", input(Local::Unchanged, vec![cand(1, "R", Some(NOW))], vec![]), UP),
            ("unsupported, no remote", input(Local::Unsupported { marker: 11 }, vec![], vec![]), UP),
            ("unsupported, remote applied", input(Local::Unsupported { marker: 11 }, vec![cand(1, "R", None)], vec![]), UP),
            ("unreadable new, no remote: receive only", input(Local::Unreadable { marker: 11 }, vec![], vec![]), UP),
            // Only the remote changed.
            ("unchanged, remote new", input(Local::Unchanged, vec![cand(2, "R", None)], vec![]), apply(2, "R", None)),
            ("unsupported, remote new", input(Local::Unsupported { marker: 11 }, vec![cand(2, "R", None)], vec![]), apply(2, "R", None)),
            ("remote_applied none, remote present", DecideInput {
                state: SyncState { local_marker_handled: HANDLED, remote_applied: None, joined_marker: Some(JOINED) },
                ..input(Local::Unchanged, vec![cand(1, "R", None)], vec![])
            }, apply(1, "R", None)),
            ("unreadable new + remote new: ask, keep phone's", input(Local::Unreadable { marker: 11 }, vec![cand(2, "R", None)], vec![]), ask(2, "R", None, false)),
            ("unreadable marker already handled + remote new: apply", input(Local::Unreadable { marker: HANDLED }, vec![cand(2, "R", None)], vec![]), apply(2, "R", None)),
            ("unreadable at join marker + remote new: apply", input(Local::Unreadable { marker: JOINED }, vec![cand(2, "R", None)], vec![]), apply(2, "R", None)),
            // Candidate choice: newest copy time; no time ranks last; live counts.
            ("newest of two pull answers", input(Local::Unchanged, vec![cand(2, "A", Some(NOW - 9000)), cand(3, "B", Some(NOW - 1000))], vec![]), apply(3, "B", Some(NOW - 1000))),
            ("timed answer beats untimed", input(Local::Unchanged, vec![cand(3, "B", None), cand(2, "A", Some(NOW - 9000))], vec![]), apply(2, "A", Some(NOW - 9000))),
            ("live clip newer than pull answer", input(Local::Unchanged, vec![cand(2, "A", Some(NOW - 9000))], vec![cand(4, "LIVE", Some(NOW - 10))]), apply(4, "LIVE", Some(NOW - 10))),
            ("pull answer newer than live clip", input(Local::Unchanged, vec![cand(2, "A", Some(NOW - 5))], vec![cand(4, "LIVE", Some(NOW - 900))]), apply(2, "A", Some(NOW - 5))),
            ("newest already applied: nothing", input(Local::Unchanged, vec![cand(2, "A", Some(NOW - 9000)), cand(1, "B", Some(NOW))], vec![]), UP),
            // Only the phone changed.
            ("local plain, no remote", input(l(None), vec![], vec![]), Decision::SendLocal),
            ("local plain, remote applied", input(l(None), vec![cand(1, "R", None)], vec![]), Decision::SendLocal),
            ("local sensitive", input(changed(11, "L", Sensitive, None), vec![], vec![]), Decision::SkipSensitive),
            ("local unknown sensitivity", input(changed(11, "L", Unknown, None), vec![], vec![]), Decision::SkipSensitive),
            // M11: content from before joining is never sent.
            ("local at join marker, no remote", input(changed(JOINED, "L", Plain, None), vec![], vec![]), UP),
            ("local at join marker, remote new", input(changed(JOINED, "L", Plain, None), vec![cand(2, "R", None)], vec![]), apply(2, "R", None)),
            ("no join marker recorded: change counts", DecideInput {
                state: SyncState { local_marker_handled: HANDLED, remote_applied: None, joined_marker: None },
                ..input(changed(JOINED, "L", Plain, None), vec![], vec![])
            }, Decision::SendLocal),
            // Both changed.
            ("both, same content: adopt", input(l(None), vec![cand(2, "L", None)], vec![]), Decision::UpToDate { adopt: Some(ver(2)) }),
            ("both, iPhone (no local time)", input(l(None), vec![cand(2, "R", Some(NOW))], vec![]), ask(2, "R", Some(NOW), true)),
            ("both, remote has no time", input(l(Some(NOW)), vec![cand(2, "R", None)], vec![]), ask(2, "R", None, true)),
            ("both, local newer by 3 s", input(l(Some(NOW)), vec![cand(2, "R", Some(NOW - 3000))], vec![]), Decision::SendLocal),
            ("both, local newer by 3 s but sensitive", input(changed(11, "L", Sensitive, Some(NOW)), vec![cand(2, "R", Some(NOW - 3000))], vec![]), Decision::SkipSensitive),
            ("both, remote newer by 3 s", input(l(Some(NOW - 3000)), vec![cand(2, "R", Some(NOW))], vec![]), apply(2, "R", Some(NOW))),
            ("both, 2 s apart exactly: ask", input(l(Some(NOW)), vec![cand(2, "R", Some(NOW - 2000))], vec![]), ask(2, "R", Some(NOW - 2000), true)),
            ("both, 1 s apart: ask", input(l(Some(NOW - 1000)), vec![cand(2, "R", Some(NOW))], vec![]), ask(2, "R", Some(NOW), true)),
            ("both, close and sensitive: ask, keep phone's", input(changed(11, "L", Unknown, Some(NOW)), vec![cand(2, "R", Some(NOW))], vec![]), ask(2, "R", Some(NOW), false)),
            ("both, local time in the future: untrusted, ask", input(l(Some(NOW + 60_000)), vec![cand(2, "R", Some(NOW - 9000))], vec![]), ask(2, "R", Some(NOW - 9000), true)),
            ("both, local time 5 s ahead: still trusted", input(l(Some(NOW + 5000)), vec![cand(2, "R", Some(NOW - 9000))], vec![]), Decision::SendLocal),
            ("both, live clip is the remote side", input(l(Some(NOW - 5000)), vec![], vec![cand(4, "LIVE", Some(NOW - 10))]), apply(4, "LIVE", Some(NOW - 10))),
        ]
    }

    #[test]
    fn decision_table() {
        for (name, input, want) in table() {
            assert_eq!(decide(&input), want, "case: {name}");
        }
    }

    /// Every combination of join marker × local state × sensitivity ×
    /// remote (none / applied / new, with or without time, older / close /
    /// newer) × live buffer × peers online, checked against the invariants
    /// the rules promise.
    #[test]
    fn invariants_over_all_combinations() {
        let locals = |t: Option<u64>| -> Vec<Local> {
            let mut v = vec![
                Local::Unchanged,
                Local::Unreadable { marker: 11 },
                Local::Unreadable { marker: HANDLED },
                Local::Unsupported { marker: 11 },
            ];
            for m in [11, JOINED] {
                for s in [Plain, Sensitive, Unknown] {
                    v.push(changed(m, "L", s, t));
                    v.push(changed(m, "R2", s, t)); // same content as the new remote
                }
            }
            v
        };
        let times = [None, Some(NOW - 10_000), Some(NOW - 1500), Some(NOW), Some(NOW + 1500), Some(NOW + 10_000), Some(NOW + 60_000)];
        let remotes = |t: Option<u64>| vec![vec![], vec![cand(1, "R1", t)], vec![cand(2, "R2", t)], vec![cand(1, "R1", t), cand(2, "R2", t)]];
        let mut n = 0;
        for joined in [None, Some(JOINED)] {
            for lt in times {
                for local in locals(lt) {
                    for rt in times {
                        for remote in remotes(rt) {
                            for live in [vec![], vec![cand(3, "R3", Some(NOW))]] {
                                for online in [0, 2] {
                                    let inp = DecideInput {
                                        state: SyncState { local_marker_handled: HANDLED, remote_applied: Some(ver(1)), joined_marker: joined },
                                        local: local.clone(),
                                        remote: remote.clone(),
                                        live: live.clone(),
                                        online_peers: online,
                                        now_ms: NOW,
                                    };
                                    check(&inp, decide(&inp));
                                    n += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(n > 10_000, "only {n} combinations");
    }

    fn check(inp: &DecideInput, d: Decision) {
        let ctx = || format!("{inp:?} -> {d:?}");
        if inp.online_peers == 0 {
            assert_eq!(d, Decision::NoPeers, "{}", ctx());
            return;
        }
        let local_sendable = matches!(&inp.local, Local::Changed { sensitivity: Plain, .. });
        let before_join =
            matches!(&inp.local, Local::Changed { version_hint, .. } if inp.state.joined_marker == Some(*version_hint));
        match &d {
            Decision::NoPeers => panic!("NoPeers with peers online: {}", ctx()),
            // Only sendable, post-join phone content is ever sent.
            Decision::SendLocal => assert!(local_sendable && !before_join, "{}", ctx()),
            Decision::SkipSensitive => {
                assert!(matches!(&inp.local, Local::Changed { .. }) && !local_sendable && !before_join, "{}", ctx())
            }
            Decision::ApplyRemote { remote } | Decision::AskUser { remote, .. } => {
                // Never a version already applied; always the newest-ranked candidate.
                assert_ne!(Some(&remote.version), inp.state.remote_applied.as_ref(), "{}", ctx());
                assert_eq!(Some(remote), newest(inp), "{}", ctx());
                // Never overwrite unreadable new phone content without asking.
                if let Local::Unreadable { marker } = &inp.local {
                    if *marker != HANDLED && inp.state.joined_marker != Some(*marker) {
                        assert!(matches!(d, Decision::AskUser { local_sendable: false, .. }), "{}", ctx());
                    }
                }
                if let Decision::AskUser { local_sendable: s, .. } = &d {
                    assert!(!s || local_sendable, "{}", ctx());
                }
            }
            Decision::UpToDate { adopt: Some(v) } => {
                let Local::Changed { hash, .. } = &inp.local else { panic!("adopt without local content: {}", ctx()) };
                let n = newest(inp).unwrap();
                assert_eq!((&n.version, &n.content_hash), (v, hash), "{}", ctx());
            }
            Decision::UpToDate { adopt: None } => {
                // Nothing pending: no new remote, and no sendable local change.
                let remote_new = newest(inp).is_some_and(|c| Some(&c.version) != inp.state.remote_applied.as_ref());
                assert!(!remote_new, "{}", ctx());
                assert!(!matches!(&inp.local, Local::Changed { .. }) || before_join, "{}", ctx());
            }
        }
    }

    #[test]
    fn json_shapes_for_the_bridges() {
        let inp: DecideInput = serde_json::from_str(
            r#"{"state":{"local_marker_handled":10,"remote_applied":null,"joined_marker":5},
                "local":{"state":"changed","version_hint":11,"hash":"L","sensitivity":"not_sensitive","copied_at_ms":null},
                "remote":[{"from":"mac","version":{"source":"mac","source_instance":"i1","source_seq":2},"content_hash":"R","copied_at_ms":null}],
                "online_peers":1,"now_ms":1000000}"#,
        )
        .unwrap();
        assert!(inp.live.is_empty());
        let out = serde_json::to_string(&decide(&inp)).unwrap();
        assert_eq!(
            out,
            r#"{"decision":"ask_user","remote":{"from":"mac","version":{"source":"mac","source_instance":"i1","source_seq":2},"content_hash":"R","copied_at_ms":null},"local_sendable":true}"#
        );
        assert_eq!(serde_json::to_string(&Decision::NoPeers).unwrap(), r#"{"decision":"no_peers"}"#);
        assert_eq!(serde_json::to_string(&Decision::UpToDate { adopt: None }).unwrap(), r#"{"decision":"up_to_date","adopt":null}"#);
        let unchanged: Local = serde_json::from_str(r#"{"state":"unchanged"}"#).unwrap();
        assert_eq!(unchanged, Local::Unchanged);
    }
}
