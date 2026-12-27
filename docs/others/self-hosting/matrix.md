# Matrix integration

WorkAdventure can be integrated with a Matrix server to provide a chat in the game.
In order to do so, you will first need to set up OpenID Connect authentication on both [WorkAdventure](openid.md) and your Matrix server.

We have tested this integration with [Synapse](https://matrix-org.github.io/synapse/latest/).

## Architecture

Both WorkAdventure and Synapse must be configured to use the same OpenID Connect provider.

```mermaid
graph LR
    A[WorkAdventure] --> B[OpenID Connect Provider]
    C[Synapse] --> B[OpenID Connect Provider]
    A --> C
```

> [!NOTE]
> Synapse can also delegate its authentication to the
> [Matrix Authentication Service (MAS)](https://element-hq.github.io/matrix-authentication-service/), which clients
> that log in with native OpenID Connect, such as Element X, need for SSO. WorkAdventure works with both setups: see
> [Using the Matrix Authentication Service](#using-the-matrix-authentication-service-mas). The sections below describe
> the classic setup, where Synapse talks to the OpenID Connect provider itself.

## Synapse configuration

### OpenID Connect provider

Follow the documentation at https://matrix-org.github.io/synapse/latest/openid.html to configure Synapse with your OpenID Connect provider.

> [!WARNING]
> You will set up 2 different "applications" in your OpenID Connect provider: one for WorkAdventure and one for Synapse.
> Each application must have its own client ID, client secret and redirect URI.  
> Do not use the same client ID for both applications.

Some important parts of the configuration are:

Depending on your OpenID Connect provider, you will need to use the `user_mapping_provider` option to map the OpenID Connect users to a Matrix user ID.
The hardest part is finding the right value for the _local part_ of the identifier. This is the part before the `:` in the Matrix user ID (e.g. `@localpart:matrix.org`).

For example, if your OpenID Connect provider returns the `email` claim, you can use the following configuration:

```
oidc_providers:
  - idp_id: <some-id>
    idp_name: <some-name>
    issuer: "https://<provider-url>"
    
    # Use skip_verification if your OpenID Connect provider is not using a valid certificate or is using HTTP instead of HTTPS.
    # skip_verification: true
    client_id: "<client-id>"
    client_secret: "<client-secret>"
    scopes: ["openid", "email", "profile"]

    # In case your OpenID Connect provider does not provide the claims in the ID token, but only provides them in the userinfo endpoint, use the option below:
    # user_profile_method: "userinfo_endpoint"

    user_mapping_provider:
      config:
        # Here, we are using the beginning of the email as the local part of the Matrix user ID.
        # For example, if the email is "john.doe@example", the local part will be "john.doe".
        # You can customize this to your needs.
        localpart_template: "{{ user.email.split('@')[0] }}"
        display_name_template: "{{ user.name }}"
        email_template: "{{ user.email }}"
```        

Use the `sso.client_whitelist` option to skip the Matrix "Continue to your account" page.
(With MAS, this option has no effect: see [Skipping the "Continue" page](#skipping-the-continue-page).)
You should whitelist the URL of your WorkAdventure instance. Don't forget to end the URL with a `/`.

```
sso:
  client_whitelist:
    # Replace the URL below with the URL of your WorkAdventure instance. Don't forget the trailing slash.
    - http://play.workadventure.localhost/
```

### Administrator

In addition to providing the OpenID Connect configuration, you will need to provide an administrator user to the WorkAdventure
integration. This user will be used by WorkAdventure to create rooms and invite users to those rooms.

You can create a new user in Synapse using the `register_new_matrix_user` script:

```
register_new_matrix_user -u admin-wa -p mypassword -c /etc/matrix-synapse/homeserver.yaml -a http://localhost:8008
```

See https://manpages.debian.org/testing/matrix-synapse/register_new_matrix_user.1.en.html


### Configuring WorkAdventure to point to the Synapse server

#### With docker-compose

If you are using docker-compose to start WorkAdventure, you can set the following environment variables in your `.env` file:

```
# The internal URL of the Matrix server. This is the URL that the WorkAdventure server will use to communicate with the Matrix server.
# If your Matrix server is running on the same Docker host as WorkAdventure, you can use the container name as the hostname.
# If your Matrix server is running out of Docker, use the full URL.
MATRIX_API_URI=
# The public URL of the Matrix server. This is the URL that the WorkAdventure clients will use to communicate with the Matrix server.
MATRIX_PUBLIC_URI=
# The Matrix server name used in Matrix user and room IDs. This must match the server_name in the Synapse configuration.
MATRIX_DOMAIN=
# A valid Matrix user that will be used to create rooms and invite users.
MATRIX_ADMIN_USER=
MATRIX_ADMIN_PASSWORD=
# Optional: an access token of MATRIX_ADMIN_USER, used instead of the password (see below).
#MATRIX_ADMIN_ACCESS_TOKEN=
```

#### With the Helm chart

If you are using the Helm chart to deploy WorkAdventure, you can set the following values in your `values.yaml` file:

**values.yaml**
```yaml
play:
  env:
    # The internal URL of the Matrix server. This is the URL that the WorkAdventure server will use to communicate with the Matrix server.
    # If your Matrix server is running on the same Kubernetes namespace as WorkAdventure, you can use the service name as the hostname.
    # If your Matrix server is running out of the Kubernetes namespace, use the full URL.
    MATRIX_API_URI: ""
    # The public URL of the Matrix server. This is the URL that the WorkAdventure clients will use to communicate with the Matrix server.
    MATRIX_PUBLIC_URI: ""
    # The Matrix server name used in Matrix user and room IDs. This must match the server_name in the Synapse configuration.
    MATRIX_DOMAIN: ""
    # A valid Matrix user that will be used to create rooms and invite users.
    MATRIX_ADMIN_USER: ""
  secretEnv:
    MATRIX_ADMIN_PASSWORD: ""
    # Optional: an access token of MATRIX_ADMIN_USER, used instead of the password (see below).
    # MATRIX_ADMIN_ACCESS_TOKEN: ""
```

#### Using an access token instead of a password

By default, WorkAdventure logs in as `MATRIX_ADMIN_USER` with `MATRIX_ADMIN_PASSWORD` and caches the token it gets.
If you set `MATRIX_ADMIN_ACCESS_TOKEN`, WorkAdventure uses this token as is and never logs in. The password is then not needed.

You need the token if your Synapse delegates its authentication to the
[Matrix Authentication Service](https://element-hq.github.io/matrix-authentication-service/) (MAS):
password login is no longer available to WorkAdventure when passwords are turned off in MAS.

To issue a token:

- **Without MAS**, log in once as the admin user and keep the `access_token` from the response:

  ```bash
  curl -X POST https://matrix.example.com/_matrix/client/v3/login \
    -H 'Content-Type: application/json' \
    -d '{"type":"m.login.password","identifier":{"type":"m.id.user","user":"admin"},"password":"...","initial_device_display_name":"workadventure-services"}'
  ```

  Do not ask for a refresh token: the access token must not expire.
- **With MAS**, use `mas-cli manage issue-compatibility-token <admin user> <device id> --yes-i-want-to-grant-synapse-admin-privileges`.

If the token is revoked (for instance by logging out its device), WorkAdventure logs an error mentioning
`MATRIX_ADMIN_ACCESS_TOKEN` and every Matrix call it makes as the administrator fails until you set a new token and restart.

## Using the Matrix Authentication Service (MAS)

When Synapse delegates its authentication to MAS, MAS talks to the OpenID Connect provider and Synapse no longer does.
The WorkAdventure chat still logs in the way it does with the classic setup: it starts the Matrix SSO login
(`/_matrix/client/v3/login/sso/redirect`), which MAS serves as a "compatibility" login, and gets back to
`<PUSHER_URL>/matrix-callback` with a login token.

```mermaid
graph LR
    A[WorkAdventure] --> B[OpenID Connect Provider]
    D[MAS] --> B
    C[Synapse] --> D
    A --> C
```

Follow the [MAS documentation](https://element-hq.github.io/matrix-authentication-service/setup/) to install MAS and
make Synapse delegate to it. The points below are the ones that matter for WorkAdventure.

### OpenID Connect provider

Declare the provider of WorkAdventure as an upstream provider of MAS, with its own client (not the client of
WorkAdventure).
Its redirect URI is `https://<MAS public URL>/upstream/callback/<provider id>`.

```yaml
upstream_oauth2:
  providers:
    - id: 01M95VVA48KVVDPD9MBKGMQPDX # any ULID, it is part of the redirect URI
      issuer: "https://<provider-url>"
      client_id: "<client-id>"
      client_secret: "<client-secret>"
      token_endpoint_auth_method: client_secret_basic
      scope: "openid email profile"
      claims_imports:
        # No "create your account" screen between WorkAdventure and the chat.
        skip_confirmation: true
        localpart:
          action: require
          template: "{{ user.email.split('@')[0] }}"
        displayname:
          action: force
          template: "{{ user.name }}"
        email:
          action: force
          template: "{{ user.email }}"
```

As with Synapse, the `localpart` template decides the Matrix user ID: it must give the same value as before for
existing users. If you only have one upstream provider and turn off passwords (`passwords.enabled: false`), MAS sends
users straight to it.

> [!WARNING]
> MAS (checked with version 1.31) reads the ID token of the provider more strictly than Synapse. The `iat` and `exp` claims must be whole numbers
> of seconds: a provider that writes them with decimals (for instance `1796990358.759901`) makes every login fail with
> `invalid claim "exp"` on `/upstream/callback`, while Synapse accepted them.

### Skipping the "Continue" page

MAS shows a "Continue to …?" page before it sends the login token back to WorkAdventure, and it has no equivalent of
Synapse's `sso.client_whitelist`. Without a change, users click through this page each time the chat logs in.

To skip it for WorkAdventure only, override the `pages/sso.html` template of MAS: copy the templates of your MAS
version into the folder of the `templates.path` setting, and add this block just before `{% endblock content %}` in
`pages/sso.html`, with your own pusher URL:

```html
{%- set redirect = login.redirect_uri | string -%}
{%- if redirect is startingwith("https://play.example.com/matrix-callback") %}
{{ include_asset('src/entrypoints/form-post.ts') | indent(2) | safe }}
{%- endif %}
```

It submits the "Continue" form at once when the login goes back to `<PUSHER_URL>/matrix-callback`. Keep the exact
prefix, with the path: a broader match would let a crafted link send a login token to another site. Check the block
again after each MAS upgrade, since the template can change.

### Administrator token

WorkAdventure logs its administrator in with a password. Under MAS, this login is refused when passwords are turned
off (`passwords.enabled: false`). Set
`MATRIX_ADMIN_ACCESS_TOKEN` instead, issued with `mas-cli` (see
[Using an access token instead of a password](#using-an-access-token-instead-of-a-password)).

### Guest access

MAS does not support guest accounts: set `allow_guest_access: false` in Synapse. WorkAdventure does not register
guests.

### Migrating an existing Synapse

`mas-cli syn2mas` copies the users, their links to the OpenID Connect provider and their sessions from Synapse to MAS,
so that users keep their Matrix ID and the chat stays logged in. Set `synapse_idp_id` on the upstream provider to
`oidc-<idp_id>`, where `<idp_id>` is the `idp_id` of the provider in Synapse's `oidc_providers`: this is how syn2mas
finds the existing links. Run `syn2mas check` and `syn2mas migrate --dry-run` while Synapse runs, then `syn2mas
migrate` with Synapse stopped and MAS not started yet, on an empty MAS database, before Synapse starts with the
delegated configuration. See the
[syn2mas documentation](https://element-hq.github.io/matrix-authentication-service/setup/migration.html).

## Custom Matrix homeservers (not the reference Synapse setup)

WorkAdventure is tested against a **Synapse**-style stack with **OpenID Connect** configured as described above. If you use **another Matrix server** (Dendrite, Conduit, commercial hosting, etc.) or a **heavily customized Synapse**, be aware that:

1. **The same OIDC issuer** must be trusted by both WorkAdventure and the Matrix server, and user mapping to stable Matrix IDs must be consistent; mismatches break login or room membership.
2. **Profile APIs** (`/profile` display name and avatar) must behave per the Matrix spec. WorkAdventure syncs the in-game name and WOKA image to the user’s **global Matrix profile**; servers that restrict profile updates or media uploads may cause avatars or names not to match in chat.
3. **E2E encryption** uses the matrix-js-sdk **Rust crypto** path; very old or unusual server configurations might surface interoperability issues—check client and server logs if sync or decryption fails.
4. **Federation** is not required for WorkAdventure’s own flows, but if you federate users across rooms, ensure your homeserver’s federation and identity settings match your expectations.

**If something fails:** verify `MATRIX_PUBLIC_URI` / `MATRIX_API_URI` from both browser and server, confirm OIDC client registration (separate clients for WA and Matrix), and compare with a known-good Synapse setup from this repo’s `docker-compose` example. For application-level behaviour, see [Matrix developer notes](../contributing/matrix-dev.md).

## Developer notes

If you are looking for a developer description of the WorkAdventure / Matrix integration, you can find it in the 
[Matrix developer notes](../contributing/matrix-dev.md).
