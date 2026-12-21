# OpenID connect

WorkAdventure can be connected to any OpenID Connect compliant provider.

It uses the Authorization Code flow and supports PKCE.

To configure WorkAdventure with your OpenID Connect provider, you first need to declare
WorkAdventure as an application in your OpenID Connect provider.

The way you do this depends on the provider.

As part of this configuration, you will need to configure the "redirect URL".

For WorkAdventure, the redirect URL is: `https://play.[your-domain]/openid-callback`.

Then, you need to configure these environment variables:

- `OPENID_CLIENT_ISSUER` (*play container*): the full URL to your OpenID Connect provider
- `OPENID_CLIENT_ID` (*play container*): the ID of the OpenID client that you created in the OpenID Connect provider
- `OPENID_CLIENT_SECRET` (*play container*): the secret of the OpenID client that you created in the OpenID Connect provider
- `OPENID_PROMPT` (*play container*): whether the Authorization Server prompts the End-User for reauthentication and consent. Used as the [`prompt` parameter of the authentication request](https://openid.net/specs/openid-connect-core-1_0.html#AuthRequest) (Default: empty)
- `OPENID_LOGIN_BUTTON_PROMPT` (*play container*): the `prompt` parameter added when the user clicks the "Login" button, but not when a world requires a sign-in and sends them to it. Signing out of WorkAdventure does not sign the user out of the provider, so without it the next click on "Login" would sign them straight back in. (Default: `select_account` for Google, which does not support `login`, and Microsoft; `login` for other providers)

There are additional environment variables which can be used to configure the OpenID login process further:
- `OPENID_USERNAME_CLAIM` (*play container*): the claim attribute to be used as the username on login. (Default: username)
- `OPENID_LOCALE_CLAIM`: (*play container*): the claim attribute to use used as the locale on login. (Default: locale)
- `OPENID_SCOPE`: (*play container*): the OpenID scope identifiers to use (Default: openid email profile)
- `OPENID_ACCESS_TYPE`: (*play container*): the `access_type` parameter to send on the authorization request. Set to `offline` to get a refresh token from Google-style providers (spec-compliant providers should instead add `offline_access` to `OPENID_SCOPE`). When a refresh token is obtained, WorkAdventure uses it to renew the access token instead of forcing the user to log in again once it expires.

## Signing out

By default, signing out of WorkAdventure leaves the user signed in to the OpenID Connect provider: the next login
may then happen without asking anything.

Set `OPENID_RP_INITIATED_LOGOUT=true` (*play container*) to also sign the user out of the provider, with
[OpenID Connect RP-Initiated Logout](https://openid.net/specs/openid-connect-rpinitiated-1_0.html). The provider must
advertise an `end_session_endpoint`, and you must register this "post logout redirect URI" in the provider:
`https://play.[your-domain]/logout-callback`.

## Complete flow

For developers, here is the complete flow:

**Login diagram**
```mermaid
sequenceDiagram
    Front->>+Pusher: /login-screen - Call this URL to connect users
    Pusher->>+Pusher: Define your map connection
    Pusher->>+OpenID Provider: Query authorization URL
    OpenID Provider->>+Pusher: Returns login URL
    Pusher->>+Front: HTTP 302 to Login provider + set 3 cookies (playUri, code_verifier, oidc_state)
    Front->>+Login provider: Redirect to login provider with parameter "login_challenge"
    Login provider->>+Login provider: Login process with your login / consent page
    Login provider->>+Pusher: Redirect to /openid-callback with auth token
    Pusher->>+Pusher: Validates code_verifier and state
    Pusher->>+Login provider: Fetch auth token
    Login provider->>+Pusher: Returns auth token
    Pusher->>+Pusher: Generates JWT token containing OIDC auth token
    Pusher->>+Front: HTTP 302 to /?token=xxx - Redirects to play, with JWT token in parameter
    Front->>+Front: Stores JWT token
```

**Page loading diagram**
```mermaid
sequenceDiagram
    Front->>+Pusher: /me?token=x&playUri=y - Fetch data about current user
    Pusher->>+Pusher: Check JWT token validity
    Pusher->>+Admin: (optional - fetch additional user data)
    Admin->>+Pusher: Returns user data
    Pusher->>+OpenID Provider: Get user info (used to validate auth token)
    OpenID Provider->>+Pusher: Returns user info
    Pusher->>+Front: Returns user data
```
