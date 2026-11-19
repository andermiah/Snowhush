//! Live Weather: what falls follows the weather in the city named in the settings, as Open-Meteo reports it. Asking
//! the web can stall for as long as the network does, so it runs on a thread of its own and sends what it finds to
//! the loop. `curl` does the asking, so the app needs no web client of its own.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use calloop::channel::Sender;
use serde::Deserialize;

use snowhush_core::modes::{self, Picked};
use snowhush_core::simulation::Mode;

use crate::light;
use crate::log;
use crate::prefs;
use crate::snow::Command;

const EVERY: Duration = Duration::from_secs(15 * 60);
const GEOCODING: &str = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST: &str = "https://api.open-meteo.com/v1/forecast";
/// How much falls when the sky is dry and the season's kind falls instead.
const SEASON_INTENSITY: u32 = 50;

/// Starts the weather thread, off; `true` on the returned sender turns Live Weather on and asks at once, `false`
/// turns it off.
pub fn start(commands: Sender<Command>) -> mpsc::Sender<bool> {
    let (switch, switches) = mpsc::channel();
    let _ = std::thread::Builder::new().name("weather".into()).spawn(move || {
        let mut place: Option<Place> = None;
        let mut on = false;
        let mut ask_at = Instant::now();
        loop {
            let switched = if on {
                switches.recv_timeout(ask_at.saturating_duration_since(Instant::now()))
            } else {
                switches.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match switched {
                Ok(next) => {
                    on = next;
                    if !on {
                        continue;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            ask_at = Instant::now() + EVERY;
            match ask(&mut place) {
                Ok((picked, intensity)) => {
                    if commands.send(Command::Weather { picked, intensity }).is_err() {
                        return;
                    }
                }
                Err(error) => log!("weather: {error}"),
            }
        }
    });
    switch
}

/// A city and where it lies, found once for each name the settings give.
struct Place {
    city: String,
    latitude: f64,
    longitude: f64,
}

/// What falls in the city now, and how much.
fn ask(place: &mut Option<Place>) -> Result<(Option<Picked>, u32), String> {
    let city = prefs::weather_city().ok_or("no weatherCity in the settings")?;
    if place.as_ref().is_none_or(|place| place.city != city) {
        *place = Some(find(&city)?);
    }
    let place = place.as_ref().ok_or("no place")?;
    let latitude = place.latitude.to_string();
    let longitude = place.longitude.to_string();
    let forecast: Forecast = get(FORECAST, &[("latitude", &latitude), ("longitude", &longitude), ("current", "weather_code")])?;
    let code = forecast.current.weather_code;
    let month = light::local_time().map_or(1, |(_, month, _, _)| month);
    let (picked, intensity) = pick(code, month, place.latitude);
    log!("weather in {city}: code {code}, {:?} at {intensity}%", picked.map(|picked| picked.modes()));
    Ok((picked, intensity))
}

fn find(city: &str) -> Result<Place, String> {
    let found: Geocoding = get(GEOCODING, &[("name", city), ("count", "1")])?;
    let first = found.results.into_iter().next().ok_or_else(|| format!("no city called {city}"))?;
    Ok(Place { city: city.to_string(), latitude: first.latitude, longitude: first.longitude })
}

#[derive(Deserialize)]
struct Geocoding {
    #[serde(default)]
    results: Vec<Coordinates>,
}

#[derive(Deserialize)]
struct Coordinates {
    latitude: f64,
    longitude: f64,
}

#[derive(Deserialize)]
struct Forecast {
    current: Current,
}

#[derive(Deserialize)]
struct Current {
    weather_code: u32,
}

/// A GET with its query, the answer read as JSON. The arguments go to curl as they are, never through a shell.
fn get<T: for<'a> Deserialize<'a>>(url: &str, query: &[(&str, &str)]) -> Result<T, String> {
    let mut curl = std::process::Command::new("curl");
    curl.args(["--fail", "--silent", "--show-error", "--max-time", "10", "--get", url]);
    for (key, value) in query {
        curl.arg("--data-urlencode").arg(format!("{key}={value}"));
    }
    let output = curl.output().map_err(|error| format!("curl: {error}"))?;
    if !output.status.success() {
        return Err(format!("curl: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    serde_json::from_slice(&output.stdout).map_err(|error| format!("{url}: {error}"))
}

/// What falls for a WMO weather code at a month of the year, counted from 1, and a latitude, with its intensity in
/// percent. None keeps what was picked: in a dry summer nothing falls.
pub fn pick(code: u32, month: u32, latitude: f64) -> (Option<Picked>, u32) {
    match falling(code) {
        Some((kinds, intensity)) => (Some(picked(kinds)), intensity),
        None => match season(month, latitude) {
            Some(kind) => (Some(picked(&[kind])), SEASON_INTENSITY),
            None => (None, 0),
        },
    }
}

/// What falls from the sky for a WMO weather code, and how much; none for a clear, cloudy or foggy sky.
fn falling(code: u32) -> Option<(&'static [Mode], u32)> {
    const RAIN: &[Mode] = &[Mode::Rain];
    const SNOW: &[Mode] = &[Mode::Snow];
    const SLEET: &[Mode] = &[Mode::Snow, Mode::Rain];
    Some(match code {
        51 | 61 | 80 => (RAIN, 25),
        53 | 63 | 81 => (RAIN, 50),
        55 | 65 | 82 | 95 | 96 | 99 => (RAIN, 75),
        56 | 66 => (SLEET, 25),
        57 | 67 => (SLEET, 75),
        71 | 77 | 85 => (SNOW, 25),
        73 => (SNOW, 50),
        75 | 86 => (SNOW, 75),
        _ => return None,
    })
}

/// The season's kind: snow in winter, petals in spring, leaves in autumn, none in summer. Seasons run by whole
/// months, and turn round south of the equator.
fn season(month: u32, latitude: f64) -> Option<Mode> {
    let month = if latitude < 0.0 { (month + 5) % 12 + 1 } else { month };
    match month {
        12 | 1 | 2 => Some(Mode::Snow),
        3..=5 => Some(Mode::Blossom),
        9..=11 => Some(Mode::Autumn),
        _ => None,
    }
}

/// One kind alone, or two mixed.
fn picked(kinds: &[Mode]) -> Picked {
    let number = |kind: &Mode| Some(modes::number(*kind));
    let last = kinds.last().unwrap_or(&Mode::Snow);
    Picked::load(number(last), None, Some((kinds.len() > 1) as u32), [kinds.first().and_then(number), kinds.get(1).and_then(number)])
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORTH: f64 = 39.7;
    const SOUTH: f64 = -33.9;

    fn modes(code: u32, month: u32, latitude: f64) -> (Option<Vec<Mode>>, u32) {
        let (picked, intensity) = pick(code, month, latitude);
        (picked.map(|picked| picked.modes()), intensity)
    }

    #[test]
    fn snow_falls_as_snow_at_its_strength() {
        assert_eq!(modes(71, 7, NORTH), (Some(vec![Mode::Snow]), 25));
        assert_eq!(modes(73, 7, NORTH), (Some(vec![Mode::Snow]), 50));
        assert_eq!(modes(75, 7, NORTH), (Some(vec![Mode::Snow]), 75));
        assert_eq!(modes(86, 7, NORTH), (Some(vec![Mode::Snow]), 75));
    }

    #[test]
    fn rain_drizzle_and_storms_fall_as_rain() {
        assert_eq!(modes(51, 1, NORTH), (Some(vec![Mode::Rain]), 25));
        assert_eq!(modes(63, 1, NORTH), (Some(vec![Mode::Rain]), 50));
        assert_eq!(modes(82, 1, NORTH), (Some(vec![Mode::Rain]), 75));
        assert_eq!(modes(95, 1, NORTH), (Some(vec![Mode::Rain]), 75));
    }

    #[test]
    fn sleet_and_freezing_rain_mix_snow_and_rain() {
        assert_eq!(modes(66, 1, NORTH), (Some(vec![Mode::Snow, Mode::Rain]), 25));
        assert_eq!(modes(67, 1, NORTH), (Some(vec![Mode::Snow, Mode::Rain]), 75));
    }

    #[test]
    fn a_dry_sky_shows_the_season_at_half() {
        for code in [0, 1, 2, 3, 45, 48] {
            assert_eq!(modes(code, 1, NORTH), (Some(vec![Mode::Snow]), 50));
            assert_eq!(modes(code, 4, NORTH), (Some(vec![Mode::Blossom]), 50));
            assert_eq!(modes(code, 10, NORTH), (Some(vec![Mode::Autumn]), 50));
        }
    }

    #[test]
    fn nothing_falls_in_a_dry_summer() {
        assert_eq!(modes(0, 7, NORTH), (None, 0));
    }

    #[test]
    fn seasons_turn_round_south_of_the_equator() {
        assert_eq!(modes(0, 7, SOUTH), (Some(vec![Mode::Snow]), 50));
        assert_eq!(modes(0, 10, SOUTH), (Some(vec![Mode::Blossom]), 50));
        assert_eq!(modes(0, 4, SOUTH), (Some(vec![Mode::Autumn]), 50));
        assert_eq!(modes(0, 12, SOUTH), (None, 0));
        assert_eq!(modes(0, 1, SOUTH), (None, 0));
    }
}
