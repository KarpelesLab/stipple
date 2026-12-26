//! The game service's player in the [`App`]: [`App::on_game_player`]. See
//! `docs/game-services.md`.

use crate::App;
use crate::platform::GamePlayer;

/// Hears the game service's player (see [`App::on_game_player`]).
pub(crate) type GamePlayerFn<S> = Box<dyn FnMut(&mut S, &GamePlayer)>;

impl<S: 'static> App<S> {
    /// Call `hook` with the [`GamePlayer`] each time the game service's
    /// answer changes: the first answer after
    /// [`authenticate`](crate::platform::GameServices::authenticate)
    /// (signed in, or not and why), a sign-in through
    /// [`sign_in`](crate::platform::GameServices::sign_in), a player who
    /// signed out of Game Center in Settings and came back. The views are
    /// built again after each change, so a view that only shows the player
    /// can read [`GameServices::player`](crate::platform::GameServices::player)
    /// and needs no hook.
    ///
    /// The hook starts nothing: call `authenticate` when the game can show
    /// the sign-in sheet (Apple asks for it early, at launch). See
    /// `docs/game-services.md`.
    ///
    /// ```no_run
    /// # use stipple::prelude::*;
    /// use stipple::platform::{GamePlayer, game_services};
    /// #[derive(Default)]
    /// struct State { player: Option<String>, sign_in_button: bool }
    /// # fn view(_: &State, _: &mut Cx<State>) -> Element { spacer() }
    /// game_services().authenticate();
    /// App::new(State::default(), view)
    ///     .on_game_player(|s, p: &GamePlayer| {
    ///         s.player = p.authenticated.then(|| p.display_name.clone());
    ///         s.sign_in_button = !p.authenticated && p.can_sign_in;
    ///     })
    ///     .run();
    /// ```
    pub fn on_game_player(mut self, hook: impl FnMut(&mut S, &GamePlayer) + 'static) -> Self {
        self.game_player = Some(Box::new(hook));
        self
    }

    /// The player changed: tell the hook and rebuild the views (one may read
    /// [`GameServices::player`](crate::platform::GameServices::player)).
    /// Returns whether the windows need drawing.
    pub(crate) fn game_player_changed(&mut self, player: &GamePlayer) -> bool {
        if let Some(hook) = self.game_player.as_mut() {
            hook(&mut self.state, player);
        }
        for pane in &mut self.panes {
            pane.dirty = true;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::platform::{GamePlayer, GameServicesError};
    use crate::prelude::*;

    #[derive(Default)]
    struct State {
        name: Option<String>,
        id: String,
        offer_sign_in: bool,
        heard: u32,
    }

    fn view(_: &State, _: &mut Cx<State>) -> Element {
        spacer()
    }

    #[test]
    fn the_hook_hears_each_player() {
        let mut app = App::new(State::default(), view).on_game_player(|s, p| {
            s.heard += 1;
            s.name = p.authenticated.then(|| p.display_name.clone());
            s.id = p.id.clone();
            s.offer_sign_in = !p.authenticated && p.can_sign_in;
        });
        // Not signed in at launch, a sign-in screen waiting.
        assert!(app.game_player_changed(&GamePlayer::signed_out(None, true)));
        assert!(app.state.offer_sign_in);
        assert_eq!(app.state.name, None);
        // Signed in through it.
        app.game_player_changed(&GamePlayer::signed_in("G:42", "Ayla").team_id("T:42"));
        assert_eq!(app.state.name.as_deref(), Some("Ayla"));
        assert_eq!(app.state.id, "G:42");
        assert!(!app.state.offer_sign_in);
        // Signed out in Settings.
        app.game_player_changed(&GamePlayer::signed_out(
            Some(GameServicesError::NotSignedIn),
            false,
        ));
        assert_eq!(app.state.name, None);
        assert!(app.state.id.is_empty());
        assert_eq!(app.state.heard, 3);
    }

    #[test]
    fn without_a_hook_the_views_are_built_again() {
        let mut app = App::new(State::default(), view);
        for pane in &mut app.panes {
            pane.dirty = false;
        }
        assert!(app.game_player_changed(&GamePlayer::signed_in("p", "P")));
        assert!(app.panes.iter().all(|p| p.dirty));
    }
}
