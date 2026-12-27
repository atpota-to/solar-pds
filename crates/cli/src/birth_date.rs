//! The `birth-date` command: shows, sets and takes out the birth date that is
//! kept with an account's preferences for the Bluesky app.
//!
//! The app sets it itself where it is signed in with the account's main
//! password. Here it never is, and what it may not do is done here. What apps
//! are told of it is in [`solarpds_server::age`].

use crate::{USAGE, account_of, now_micros, open};
use solarpds_drisl::Value;
use solarpds_server::age::{self, Day};

/// The oldest that anybody is taken to be, in years. The longest that a person
/// is known to have lived is 122.
const OLDEST: u16 = 130;

/// The `birth-date` command.
pub fn birth_date(args: &[String]) -> Result<(), String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (store, did, change) = match args.as_slice() {
        [store, did] => (store, did, None),
        [store, did, change] => (store, did, Some(*change)),
        _ => return Err(USAGE.into()),
    };
    let today = Day::at(now_micros()?).ok_or("this machine's clock is set past the year 9999")?;
    let change = match change {
        None => None,
        Some("remove") => Some(None),
        Some(text) => Some(Some(read(text, today)?)),
    };
    let store = open(store, false)?;
    let account = account_of(&store, did)?;
    if let Some(born) = change {
        store
            .change_preferences::<Box<dyn std::error::Error>>(&account, |kept| {
                let before = list(kept)?;
                let count = before.len();
                let after = age::with_birth_date(before, born);
                if born.is_none() && after.len() == count {
                    return Err(format!("{did} has no birth date").into());
                }
                let mut bytes = Vec::new();
                if !Value::Array(after).encode(&mut bytes) {
                    return Err("the preferences kept cannot be written".into());
                }
                Ok(bytes)
            })
            .map_err(|e| e.to_string())?;
    }
    let kept = store.preferences(&account).map_err(|e| e.to_string())?;
    show(did, &list(kept.as_deref())?, today);
    Ok(())
}

/// The preferences kept, as a list.
fn list(kept: Option<&[u8]>) -> Result<Vec<Value>, String> {
    match kept.map(Value::decode).transpose() {
        Ok(None) => Ok(Vec::new()),
        Ok(Some(Value::Array(items))) => Ok(items),
        Ok(Some(_)) => Err("the preferences kept are not a list".into()),
        Err(e) => Err(format!("the preferences kept: {e}")),
    }
}

/// The birth date somebody typed, if it can be one.
fn read(text: &str, today: Day) -> Result<Day, String> {
    let born = Day::parse(text).ok_or_else(|| {
        format!("{text:?} is not a day: give the birth date as yyyy-mm-dd, such as 1990-05-17")
    })?;
    match born.age_on(today) {
        None => Err(format!(
            "{born} has not come yet: by this machine's clock it is {today}"
        )),
        Some(years) if years > OLDEST => Err(format!("{born} is {years} years ago")),
        Some(_) => Ok(born),
    }
}

/// Says what is kept, and what apps are told.
fn show(did: &str, kept: &[Value], today: Day) {
    let born = age::birth_date(kept);
    match born {
        Some(born) => println!("birth date of {did}: {born}"),
        // Another server may have taken what is no day, and may read it as one.
        None if !age::dated(kept).is_empty() => println!(
            "a birth date is kept for {did} that cannot be read, and goes along with a move as it \
             is: give the right one as yyyy-mm-dd, or remove to take it out"
        ),
        None => println!("no birth date is kept for {did}"),
    }
    let Some(declared) = age::declared(kept, Some(today)) else {
        match born {
            Some(_) => println!(
                "apps are told nothing of it while this machine's clock says it is {today}"
            ),
            None => println!("apps are told nothing of an age"),
        }
        return;
    };
    let ages: Vec<String> = age::reached(&declared)
        .iter()
        .map(|(years, is)| format!("{years} or older, {}", if *is { "yes" } else { "no" }))
        .collect();
    println!("apps are told: {}", ages.join("; "));
    match born {
        Some(_) => {
            println!("that is worked out each time one asks, and none is shown the date itself")
        }
        None => println!(
            "that came from another server, and stays as it is until a birth date is given here"
        ),
    }
}
