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

fn main() {
    let root = std::env::args_os().nth(1).unwrap();
    let mut manifest = String::new();
    for (model, expected) in [
        (MailboxDelivery::model(), "pass"),
        (BrokenDelivery::model(), "safety"),
    ] {
        bbt_yarn::model::corpus::export(model, expected, root.as_ref(), &mut manifest).unwrap();
    }
    std::fs::write(std::path::Path::new(&root).join("manifest.tsv"), manifest).unwrap();
}
