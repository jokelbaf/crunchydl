//! Interactive sign-in shared by the `login` command and the TUI.

use std::io::{self, IsTerminal};

use crunchyroll_rs::Crunchyroll;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::paths::AppPaths;

/// Sign in with a token read from a hidden prompt or piped standard input.
pub(crate) async fn sign_in(paths: &AppPaths) -> Result<Crunchyroll> {
    let token = if io::stdin().is_terminal() {
        println!(
            "Log in to crunchyroll.com in your browser, open its developer tools, and copy\n\
             the value of the `etp_rt` cookie (Application or Storage > Cookies).\n"
        );
        rpassword::prompt_password("etp_rt: ").map_err(|_| Error::TokenInput)?
    } else {
        let mut line = String::new();
        io::stdin()
            .read_line(&mut line)
            .map_err(|_| Error::TokenInput)?;
        line
    };
    crate::auth::login(paths, &Zeroizing::new(token)).await
}
