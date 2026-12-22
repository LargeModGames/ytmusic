use serde_json::{Value, json};

use crate::auth::Identity;
use crate::json::Nav;
use crate::model::Thumbnail;
use crate::parse::thumbnails;
use crate::transport::Call;
use crate::{Error, Result, YtMusic};

/// The active account.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Account {
  /// The name of the channel.
  pub name: String,
  /// The public handle, for example "@name".
  pub handle: Option<String>,
  /// The profile picture in different sizes.
  pub photo: Vec<Thumbnail>,
}

/// One login or channel that the session can act for.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AccountChoice {
  /// The name and the picture to show for the choice.
  pub account: Account,
  /// Use it with [`crate::auth::Session::with_identity`].
  pub identity: Identity,
  /// True for the choice that the session uses now.
  pub selected: bool,
}

/// Reads the fields that the menu header and an entry of the account list share.
fn read_account(entry: &Value) -> Option<Account> {
  Some(Account {
    name: entry.text_at("accountName")?,
    handle: entry.text_at("channelHandle"),
    photo: entry.at("accountPhoto").map(thumbnails).unwrap_or_default(),
  })
}

fn is_true(entry: &Value, key: &str) -> bool {
  entry.at(key).and_then(Value::as_bool) == Some(true)
}

fn read_choice(item: &Value, auth_user: u32) -> Option<AccountChoice> {
  let page_id = item
    .list_at("serviceEndpoint.selectActiveIdentityEndpoint.supportedTokens")
    .iter()
    .find_map(|token| token.str_at("pageIdToken.pageId"));
  Some(AccountChoice {
    account: read_account(item)?,
    identity: Identity {
      auth_user,
      page_id: page_id.map(str::to_owned),
    },
    selected: is_true(item, "isSelected"),
  })
}

fn read_choices(answer: &Value, auth_user: u32) -> Vec<AccountChoice> {
  // Each Google login has a section. Only the one in use belongs to `auth_user`.
  let logins = answer.find_all("accountSectionListRenderer");
  let is_in_use = |login: &&&Value| {
    let items = login.find_all("accountItem");
    items.iter().any(|item| is_true(item, "isSelected"))
  };
  let login = logins.iter().find(is_in_use).or(logins.first());
  let mut choices: Vec<AccountChoice> = login
    .map_or(answer, |login| login)
    .find_all("accountItem")
    .into_iter()
    .filter(|item| !is_true(item, "isDisabled"))
    .filter_map(|item| read_choice(item, auth_user))
    .collect();
  choices.sort_by_key(|choice| choice.identity.page_id.is_some());
  choices
}

impl YtMusic {
  /// The account that the session acts for. It is also a check of the session.
  pub async fn account(&self) -> Result<Account> {
    let call = Call::account("account/account_menu", json!({}));
    let answer = self.send(call).await?;
    let menu = answer
      .at("actions.0.openPopupAction.popup.multiPageMenuRenderer")
      .ok_or(Error::Shape("account menu"))?;
    match menu.at("header.activeAccountHeaderRenderer") {
      Some(header) => read_account(header).ok_or(Error::Shape("account name")),
      // A guest gets the same menu without a header and without "sign out".
      None if menu.find("signOutEndpoint").is_none() => Err(Error::SessionExpired),
      None => Err(Error::Shape("account header")),
    }
  }

  /// The channels of the login, the login itself first.
  pub async fn accounts(&self) -> Result<Vec<AccountChoice>> {
    let auth_user = self.session().map_or(0, |s| s.identity().auth_user);
    let call = Call::account("account/accounts_list", json!({}));
    let choices = read_choices(&self.send(call).await?, auth_user);
    if choices.is_empty() {
      return Err(self.or_signed_out(Error::Shape("account list")).await);
    }
    Ok(choices)
  }

  /// Keeps the error, except when the account menu tells that the session ended.
  pub(crate) async fn or_signed_out(&self, error: Error) -> Error {
    match self.account().await {
      Err(ended) if ended.needs_sign_in() => ended,
      _ => error,
    }
  }

  /// Sends a change of account data. The server also answers "not signed in" for a
  /// change that the account may not make.
  pub(crate) async fn change(&self, endpoint: &str, body: Value) -> Result<Value> {
    match self.send(Call::write(endpoint, body)).await {
      Err(Error::SessionExpired | Error::Http { status: 403, .. }) => {
        Err(self.or_signed_out(Error::Rejected).await)
      }
      result => result,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::testing::{Mock, Reply, fixture};

  fn guest_menu() -> Value {
    json!({ "actions": [{ "openPopupAction": { "popup": { "multiPageMenuRenderer": {
      "sections": [{ "multiPageMenuSectionRenderer": { "items": [] } }],
      "style": "MULTI_PAGE_MENU_STYLE_TYPE_ACCOUNT",
    } } } }] })
  }

  #[tokio::test]
  async fn the_menu_header_names_the_account() {
    let mock = Mock::start([Reply::json(&fixture("doc_account_menu"))]).await;
    let account = mock.signed_in().account().await.unwrap();
    assert_eq!(account.name, "Ann");
    assert_eq!(account.handle.as_deref(), Some("@ann"));
    assert_eq!(account.photo.len(), 1);
    assert_eq!(
      mock.requests()[0].path,
      "/youtubei/v1/account/account_menu?prettyPrint=false"
    );
  }

  #[tokio::test]
  async fn a_guest_menu_ends_the_session_and_an_unknown_one_does_not() {
    let mut unknown = fixture("doc_account_menu");
    let menu = &mut unknown["actions"][0]["openPopupAction"]["popup"]["multiPageMenuRenderer"];
    menu["header"] = json!({ "newHeaderRenderer": {} });
    let mock = Mock::start([
      Reply::json(&guest_menu()),
      Reply::json(&unknown),
      Reply::json(&json!({})),
    ])
    .await;
    let client = mock.signed_in();
    assert!(matches!(client.account().await, Err(Error::SessionExpired)));
    assert!(matches!(client.account().await, Err(Error::Shape(_))));
    assert!(matches!(client.account().await, Err(Error::Shape(_))));
  }

  #[tokio::test]
  async fn the_login_comes_first_and_a_channel_has_its_page_id() {
    let mock = Mock::start([Reply::json(&fixture("doc_accounts_list"))]).await;
    let session = crate::auth::tests::session().with_identity(Identity {
      auth_user: 2,
      page_id: Some("1001".to_owned()),
    });
    let choices = mock.with_session(session).accounts().await.unwrap();
    let facts: Vec<_> = choices
      .iter()
      .map(|c| {
        (
          c.account.name.as_str(),
          c.identity.page_id.as_deref(),
          c.selected,
        )
      })
      .collect();
    assert_eq!(
      facts,
      [
        ("Ann", None, false),
        ("Ann Band", Some("1001"), true),
        ("Ann Films", Some("1002"), false)
      ]
    );
    assert!(choices.iter().all(|c| c.identity.auth_user == 2));
    let request = &mock.requests()[0];
    assert_eq!(
      request.path,
      "/youtubei/v1/account/accounts_list?prettyPrint=false"
    );
    let body = request.json();
    assert_eq!(
      body.as_object().unwrap().keys().len(),
      1,
      "only the context"
    );
  }

  #[tokio::test]
  async fn an_empty_account_list_asks_the_menu_for_the_reason() {
    let empty = json!({ "selectText": { "runs": [{ "text": "OK" }] } });
    let mock = Mock::start([
      Reply::json(&empty),
      Reply::json(&guest_menu()),
      Reply::json(&empty),
      Reply::json(&fixture("doc_account_menu")),
      Reply::json(&empty),
      Reply::new(400, "{}"),
    ])
    .await;
    let client = mock.signed_in();
    assert!(matches!(
      client.accounts().await,
      Err(Error::SessionExpired)
    ));
    for _ in 0..2 {
      assert!(matches!(client.accounts().await, Err(Error::Shape(_))));
    }
  }

  #[tokio::test]
  async fn a_refused_change_keeps_a_session_that_still_works() {
    let menu = Reply::json(&fixture("doc_account_menu"));
    let mock = Mock::start([
      Reply::new(401, "{}"),
      menu.clone(),
      Reply::new(403, "{}"),
      menu,
      Reply::new(401, "{}"),
      Reply::json(&guest_menu()),
    ])
    .await;
    let client = mock.signed_in();
    for _ in 0..2 {
      let result = client.change("browse/edit_playlist", json!({})).await;
      assert!(matches!(result, Err(Error::Rejected)));
    }
    let result = client.change("browse/edit_playlist", json!({})).await;
    assert!(matches!(result, Err(Error::SessionExpired)));
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn the_live_account_menu_of_a_guest_has_no_account() {
    let client = YtMusic::new().unwrap();
    assert!(matches!(client.account().await, Err(Error::SignInRequired)));
    let call = Call::read("account/account_menu", json!({}));
    let answer = client.send(call).await.unwrap();
    let menu = answer
      .at("actions.0.openPopupAction.popup.multiPageMenuRenderer")
      .unwrap();
    assert!(menu.at("sections").is_some());
    assert!(menu.at("header.activeAccountHeaderRenderer").is_none());
    assert!(menu.find("signOutEndpoint").is_none());
  }
}
