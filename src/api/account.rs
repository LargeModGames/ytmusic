use crate::auth::Identity;
use crate::model::Thumbnail;
use crate::{Result, YtMusic};

/// The active account.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Account {
  pub name: String,
  pub handle: Option<String>,
  pub photo: Vec<Thumbnail>,
}

/// One login or channel that the session can act for.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountChoice {
  pub account: Account,
  /// Use it with [`crate::auth::Session::with_identity`].
  pub identity: Identity,
  pub selected: bool,
}

impl YtMusic {
  pub async fn account(&self) -> Result<Account> {
    todo!()
  }

  /// The channels of the login, the login itself first.
  pub async fn accounts(&self) -> Result<Vec<AccountChoice>> {
    todo!()
  }
}
