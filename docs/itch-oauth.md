# Browser sign-in for itch.io

Heronite maintainers can register an OAuth application under an itch.io account controlled by the project. In the application's settings, register the callback exactly as `heronite://itch-auth`.

Set `HERONITE_ITCH_CLIENT_ID` to that application's public client ID when building native Linux or AppImage releases. A tester can also set it in the environment when starting Heronite. The application uses the authorization code flow with PKCE and requires no client secret. API-key sign-in is available when the browser option is unconfigured.

Heronite requests `profile:me`, `profile:owned`, `profile:collections`, `collection:view`, and `game:view:uploads`. Sign in again to authorize these permissions if an earlier key lacks them. See the [itch.io OAuth documentation](https://itch.io/docs/api/oauth#scopes).

## Manual verification

1. Start Heronite with the public client ID configured and open the itch.io account page. Select **Open in browser** and approve the request in itch.io. Confirm the browser returns to the running Heronite instance and the expected account appears.
2. Refresh the library and check a game that appears in two itch.io collections. It should appear once, with both names under **itch.io collections** in its details. Check that a collection-only title cannot download a paid upload unless itch.io authorizes it.
3. Log out. Collection-only entries should disappear while installed games remain. Use the API-key option to verify that the existing sign-in method still works.
