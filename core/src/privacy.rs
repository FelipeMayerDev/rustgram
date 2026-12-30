//! Account privacy rules, active sessions, and the 2FA cloud-password
//! status: the Telegram side of the settings' Privacy & Security section
//! (account.getPrivacy/setPrivacy, account.getAuthorizations and
//! account.getPassword).

use grammers_client::tl;
use grammers_session::types::PeerId;
use serde::Serialize;

use crate::chats::{dialog_id, resolve_peer};
use crate::error::UiError;
use crate::tg::{Handles, Telegram};

/// Which audience a privacy rule grants, as tdesktop's
/// Everybody / My contacts / Nobody radio set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Visibility {
    Everybody,
    Contacts,
    Nobody,
}

impl Visibility {
    /// The row label shared by the section summary and the rule editor.
    pub fn label(self) -> &'static str {
        match self {
            Self::Everybody => "Everybody",
            Self::Contacts => "My contacts",
            Self::Nobody => "Nobody",
        }
    }
}

/// The privacy keys the UI edits, in tdesktop's section order.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PrivacyKey {
    LastSeen,
    ProfilePhoto,
    Calls,
    Forwards,
    Birthday,
}

impl PrivacyKey {
    fn tl(self) -> tl::enums::InputPrivacyKey {
        match self {
            Self::LastSeen => tl::enums::InputPrivacyKey::StatusTimestamp,
            Self::ProfilePhoto => tl::enums::InputPrivacyKey::ProfilePhoto,
            Self::Calls => tl::enums::InputPrivacyKey::PhoneCall,
            Self::Forwards => tl::enums::InputPrivacyKey::Forwards,
            Self::Birthday => tl::enums::InputPrivacyKey::Birthday,
        }
    }
}

/// One privacy rule as the UI edits it: the base audience plus the
/// exception lists. The first pass has no user pickers, so the lists are
/// only counted in the editor and ride along unchanged on save.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacySetting {
    pub visibility: Visibility,
    /// Bare user IDs on the "always allow" exception list.
    pub always_allow: Vec<i64>,
    /// Bare user IDs on the "never allow" exception list.
    pub never_allow: Vec<i64>,
}

/// One signed-in device from account.getAuthorizations.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRow {
    pub hash: i64,
    pub device_model: String,
    pub platform: String,
    pub system_version: String,
    pub app_name: String,
    pub app_version: String,
    pub ip: String,
    pub country: String,
    pub region: String,
    /// Unix time of the first sign-in.
    pub date_created: i32,
    /// Unix time of the last activity.
    pub date_active: i32,
    pub current: bool,
}

/// Whether the 2FA cloud password exists (status only; changing it is not
/// part of the first pass).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudPasswordStatus {
    pub set: bool,
    pub hint: Option<String>,
    pub has_recovery: bool,
    /// Set while a no-password reset requested from a lost device pends.
    pub pending_reset_date: Option<i32>,
}

/// Reads one privacy rule, mapping the base rule to an audience and
/// collecting the exception lists.
pub async fn privacy_setting(tg: &Telegram, key: PrivacyKey) -> Result<PrivacySetting, UiError> {
    let handles = tg.handles().await?;
    let tl::enums::account::PrivacyRules::Rules(rules) = handles
        .client
        .invoke(&tl::functions::account::GetPrivacy {
            key: key.tl(),
        })
        .await?;
    Ok(parse_rules(&rules.rules))
}

/// Resolves one exception-list member into an InputUser, like the folder
/// editor resolves peers by ID.
async fn input_user(handles: &Handles, bare_id: i64) -> Result<tl::enums::InputUser, UiError> {
    let unknown = || UiError::new("PEER_UNKNOWN", "unknown user on a privacy exception list");
    let id = PeerId::user(bare_id).ok_or_else(unknown)?;
    let peer = resolve_peer(handles, dialog_id(id)).await?;
    match tl::enums::InputUser::from(peer) {
        user @ (tl::enums::InputUser::User(_) | tl::enums::InputUser::UserSelf) => Ok(user),
        _ => Err(unknown()),
    }
}

/// The rule list Telegram evaluates for an audience: disallow exceptions
/// first (they win for users on both lists), then allow exceptions, then
/// the base rule.
fn build_rules(
    visibility: Visibility,
    always_allow: Vec<tl::enums::InputUser>,
    never_allow: Vec<tl::enums::InputUser>,
) -> Vec<tl::enums::InputPrivacyRule> {
    use tl::enums::InputPrivacyRule as R;
    let mut rules = Vec::new();
    if !never_allow.is_empty() {
        rules.push(R::InputPrivacyValueDisallowUsers(
            tl::types::InputPrivacyValueDisallowUsers {
                users: never_allow,
            }
            .into(),
        ));
    }
    if !always_allow.is_empty() {
        rules.push(R::InputPrivacyValueAllowUsers(
            tl::types::InputPrivacyValueAllowUsers {
                users: always_allow,
            }
            .into(),
        ));
    }
    rules.push(match visibility {
        Visibility::Everybody => R::InputPrivacyValueAllowAll,
        Visibility::Contacts => R::InputPrivacyValueAllowContacts,
        Visibility::Nobody => R::InputPrivacyValueDisallowAll,
    });
    rules
}

/// Saves one privacy rule, resubmitting the exception lists unchanged.
/// Returns the rules as the server re-reads them.
pub async fn set_privacy_setting(
    tg: &Telegram,
    key: PrivacyKey,
    visibility: Visibility,
    always_allow: &[i64],
    never_allow: &[i64],
) -> Result<PrivacySetting, UiError> {
    let handles = tg.handles().await?;
    let mut always = Vec::with_capacity(always_allow.len());
    for &bare_id in always_allow {
        always.push(input_user(&handles, bare_id).await?);
    }
    let mut never = Vec::with_capacity(never_allow.len());
    for &bare_id in never_allow {
        never.push(input_user(&handles, bare_id).await?);
    }
    let tl::enums::account::PrivacyRules::Rules(rules) = handles
        .client
        .invoke(&tl::functions::account::SetPrivacy {
            key: key.tl(),
            rules: build_rules(visibility, always, never),
        })
        .await?;
    Ok(parse_rules(&rules.rules))
}

/// Maps a getPrivacy/setPrivacy answer: exception lists from the user-list
/// rules, audience from the base rule (the last one without a user list).
fn parse_rules(rules: &[tl::enums::PrivacyRule]) -> PrivacySetting {
    use tl::enums::PrivacyRule as R;
    let mut setting = PrivacySetting {
        visibility: Visibility::Everybody,
        always_allow: Vec::new(),
        never_allow: Vec::new(),
    };
    for rule in rules {
        match rule {
            R::PrivacyValueAllowUsers(list) => setting.always_allow.extend(&list.users),
            R::PrivacyValueDisallowUsers(list) => setting.never_allow.extend(&list.users),
            // "My contacts" is an allow-contacts base; a disallow-contacts
            // base means the same audience with contacts dropped, which the
            // editor reads as the contacts rule too.
            R::PrivacyValueAllowContacts | R::PrivacyValueDisallowContacts => {
                setting.visibility = Visibility::Contacts;
            }
            R::PrivacyValueAllowAll => setting.visibility = Visibility::Everybody,
            R::PrivacyValueDisallowAll => setting.visibility = Visibility::Nobody,
            _ => {}
        }
    }
    setting
}

/// Lists the account's active sessions, newest activity first.
pub async fn sessions(tg: &Telegram) -> Result<Vec<SessionRow>, UiError> {
    let handles = tg.handles().await?;
    let tl::enums::account::Authorizations::Authorizations(found) = handles
        .client
        .invoke(&tl::functions::account::GetAuthorizations {})
        .await?;
    let mut rows: Vec<SessionRow> = found
        .authorizations
        .into_iter()
        .map(|tl::enums::Authorization::Authorization(auth)| SessionRow {
            hash: auth.hash,
            device_model: auth.device_model,
            platform: auth.platform,
            system_version: auth.system_version,
            app_name: auth.app_name,
            app_version: auth.app_version,
            ip: auth.ip,
            country: auth.country,
            region: auth.region,
            date_created: auth.date_created,
            date_active: auth.date_active,
            current: auth.current,
        })
        .collect();
    rows.sort_by(|a, b| b.date_active.cmp(&a.date_active).then(b.current.cmp(&a.current)));
    Ok(rows)
}

/// Signs one other device out, or every one but this when `hash` is `None`.
pub async fn end_session(tg: &Telegram, hash: Option<i64>) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    match hash {
        Some(hash) => handles.client.invoke(&tl::functions::account::ResetAuthorization { hash }).await?,
        None => handles.client.invoke(&tl::functions::auth::ResetAuthorizations {}).await?,
    };
    Ok(())
}

/// The 2FA cloud-password status. The SRP flow to change the password is
/// not part of the first pass; this only tells the UI whether one is set.
pub async fn cloud_password_status(tg: &Telegram) -> Result<CloudPasswordStatus, UiError> {
    let handles = tg.handles().await?;
    let tl::enums::account::Password::Password(password) = handles
        .client
        .invoke(&tl::functions::account::GetPassword {})
        .await?;
    Ok(CloudPasswordStatus {
        set: password.has_password,
        hint: password.hint.filter(|hint| !hint.is_empty()),
        has_recovery: password.has_recovery,
        pending_reset_date: password.pending_reset_date,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allow_users(ids: &[i64]) -> tl::enums::PrivacyRule {
        tl::enums::PrivacyRule::PrivacyValueAllowUsers(tl::types::PrivacyValueAllowUsers {
            users: ids.to_vec(),
        })
    }

    fn disallow_users(ids: &[i64]) -> tl::enums::PrivacyRule {
        tl::enums::PrivacyRule::PrivacyValueDisallowUsers(tl::types::PrivacyValueDisallowUsers {
            users: ids.to_vec(),
        })
    }

    #[test]
    fn parse_maps_base_rules_to_audiences() {
        let cases = [
            (
                tl::enums::PrivacyRule::PrivacyValueAllowAll,
                Visibility::Everybody,
            ),
            (
                tl::enums::PrivacyRule::PrivacyValueAllowContacts,
                Visibility::Contacts,
            ),
            (
                tl::enums::PrivacyRule::PrivacyValueDisallowContacts,
                Visibility::Contacts,
            ),
            (
                tl::enums::PrivacyRule::PrivacyValueDisallowAll,
                Visibility::Nobody,
            ),
        ];
        for (rule, expected) in cases {
            let setting = parse_rules(&[rule]);
            assert_eq!(setting.visibility, expected);
            assert!(setting.always_allow.is_empty());
            assert!(setting.never_allow.is_empty());
        }
    }

    #[test]
    fn parse_collects_exception_lists() {
        let setting = parse_rules(&[
            disallow_users(&[101, 202]),
            allow_users(&[303]),
            tl::enums::PrivacyRule::PrivacyValueAllowContacts,
        ]);
        assert_eq!(setting.visibility, Visibility::Contacts);
        assert_eq!(setting.always_allow, vec![303]);
        assert_eq!(setting.never_allow, vec![101, 202]);
    }

    #[test]
    fn build_orders_disallow_allow_base() {
        let always = vec![tl::enums::InputUser::UserSelf];
        let never = vec![tl::enums::InputUser::User(tl::types::InputUser {
            user_id: 7,
            access_hash: 0,
        })];
        use tl::enums::InputPrivacyRule as R;
        let rules = build_rules(Visibility::Nobody, always, never);
        assert!(matches!(rules[0], R::InputPrivacyValueDisallowUsers(_)));
        assert!(matches!(rules[1], R::InputPrivacyValueAllowUsers(_)));
        assert!(matches!(rules[2], R::InputPrivacyValueDisallowAll));
        // With no exceptions only the base rule remains.
        let base_only = build_rules(Visibility::Everybody, Vec::new(), Vec::new());
        assert_eq!(base_only.len(), 1);
        assert!(matches!(
            base_only[0],
            R::InputPrivacyValueAllowAll
        ));
    }
}
