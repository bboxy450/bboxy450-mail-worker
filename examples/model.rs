// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
// One message digest, two possible recipients, arbitrary delivery/retry/restart.
macro_rules! mailbox {
    ($model:ident, $guard:tt) => {
        bbt_yarn::protocol! {
            pub mod $model {
                state { stored: bool = false; duplicate: bool = false; expunged: bool = false; visible: bool = false; }
                events { Deliver; WrongRecipient; Restart; Expunge; }
                on Deliver {
                    case insert when !stored => {set stored = true; set visible = true; preserve duplicate, expunged;}
                    case retry when stored => {preserve stored, visible, expunged; set duplicate = $guard;}
                }
                on WrongRecipient {case reject when true => {preserve stored, duplicate, expunged, visible; reject Unknown;}}
                on Restart {case recover when true => {preserve stored, duplicate, expunged, visible;}}
                on Expunge {
                    case remove when visible => {set visible = false; set expunged = true; preserve stored, duplicate;}
                    case absent when !visible => {preserve stored, duplicate, expunged, visible; ignore Missing;}
                }
                #[invariant(id = "MAIL-2")]
                fn removed_stays_absent() { !expunged || !visible }
                #[invariant(id = "MAIL-1")]
                fn one_copy() { !duplicate }
            }
        }
    };
}
mailbox!(MailboxDelivery, false);
mailbox!(BrokenDelivery, true);

// One external submission identity or one internal handoff. Failure may hide the outcome.
macro_rules! submission {
    ($model:ident, $retry:tt) => {
        bbt_yarn::protocol! {
            pub mod $model {
                state { claimed: bool = false; accepted: bool = false; duplicate: bool = false; }
                events { Submit; ProviderAccept; Restart; }
                on Submit {
                    case first when !claimed => {set claimed=true; preserve accepted,duplicate;}
                    case replay when claimed => {preserve claimed,accepted; set duplicate=$retry;}
                }
                on ProviderAccept {
                    case delivered when claimed => {set accepted=true; preserve claimed,duplicate;}
                    case premature when !claimed => {preserve claimed,accepted,duplicate; reject Unclaimed;}
                }
                on Restart { case recover when true => {preserve claimed,accepted,duplicate;} }
                #[invariant(id="SEND-1")]
                fn at_most_once() { !duplicate }
            }
        }
    }
}
submission!(SubmitOnce, false);
submission!(BrokenSubmit, true);

macro_rules! handoff {
    ($model:ident, $early:tt, $finish:tt) => {
        bbt_yarn::protocol! {
            pub mod $model {
                state { decision: bool = false; receipt: bool = false; advanced: bool = false; }
                events { Triage; Store; Checkpoint; Restart; }
                on Triage {case decide when true => {set decision=true; preserve receipt,advanced;}}
                on Store {
                    case record when decision => {set receipt=true; preserve advanced,decision;}
                    case unavailable when !decision => {preserve decision,receipt,advanced; ignore Untriaged;}
                }
                on Checkpoint {
                    case finish when receipt => {set advanced=$finish;preserve decision,receipt;}
                    case pending when !receipt => {set advanced=$early;preserve decision,receipt;}
                }
                on Restart {case resume when true => {preserve decision,receipt,advanced;}}
                #[fair(weak, case = Store::record)];
                #[fair(weak, case = Checkpoint::finish)];
                #[quiescent] fn pending() {decision && !advanced}
                #[terminal] fn finished() {advanced}
                #[property(id="RELAY-PROGRESS", leads_to(pending,finished))];
                #[invariant(id="RELAY-1")]
                fn cursor_has_receipt() { !advanced || receipt }
            }
        }
    }
}
handoff!(RelayCursor, false, true);
handoff!(BrokenCursor, true, true);
handoff!(StalledCursor, false, false);

// Two bindings contend for one persistent local profile. A retry can use only its reserved token.
macro_rules! named_grant {
    ($model:ident, $wrong:tt) => {
        bbt_yarn::protocol! {
            pub mod $model {
                state { reserved: bool = false; issued: bool = false; wrong_actor: bool = false; }
                events { Reserve; Issue; WrongBinding; Restart; }
                on Reserve { case reserve when true => {set reserved=true; preserve issued,wrong_actor;} }
                on Issue {
                    case matching when reserved => {set issued=true; preserve reserved,wrong_actor;}
                    case missing when !reserved => {preserve reserved,issued,wrong_actor; reject Unreserved;}
                }
                on WrongBinding {
                    case refused when reserved => {set wrong_actor=$wrong; preserve reserved,issued;}
                    case missing when !reserved => {preserve reserved,issued,wrong_actor; reject Unreserved;}
                }
                on Restart { case recover when true => {preserve reserved,issued,wrong_actor;} }
                #[invariant(id="GRANT-1")]
                fn credential_stays_bound() { !wrong_actor && (!issued || reserved) }
            }
        }
    };
}
named_grant!(NamedGrant, false);
named_grant!(BrokenNamedGrant, true);

fn main() {
    let root = std::env::args_os().nth(1).unwrap();
    let mut manifest = String::new();
    for (model, expected) in [
        (MailboxDelivery::model(), "pass"),
        (BrokenDelivery::model(), "safety"),
        (SubmitOnce::model(), "pass"),
        (BrokenSubmit::model(), "safety"),
        (RelayCursor::model(), "pass"),
        (BrokenCursor::model(), "safety"),
        (StalledCursor::model(), "liveness"),
        (NamedGrant::model(), "pass"),
        (BrokenNamedGrant::model(), "safety"),
    ] {
        bbt_yarn::model::corpus::export(model, expected, root.as_ref(), &mut manifest).unwrap();
    }
    std::fs::write(std::path::Path::new(&root).join("manifest.tsv"), manifest).unwrap();
}
