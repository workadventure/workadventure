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
> Matrix is migrating to OpenID native clients. To do this, Synapse supports a new service named
> [Matrix Authentication Service (MAS)](https://github.com/matrix-org/matrix-authentication-service). This service
> (and Synapse configured with the "experimental_features.msc3861" option) is not yet supported by WorkAdventure.
> Instead, you should configure Synapse with the classic "sso" option (see below).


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
# Optional: access to the Admin API of the Matrix Authentication Service, used instead of the password (see below).
#MAS_ADMIN_API_URI=
#MAS_ADMIN_CLIENT_ID=
#MAS_ADMIN_CLIENT_SECRET=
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
    # Optional: access to the Admin API of the Matrix Authentication Service, used instead of the password (see below).
    # MAS_ADMIN_API_URI: ""
    # MAS_ADMIN_CLIENT_ID: ""
  secretEnv:
    MATRIX_ADMIN_PASSWORD: ""
    # Optional: an access token of MATRIX_ADMIN_USER, used instead of the password (see below).
    # MATRIX_ADMIN_ACCESS_TOKEN: ""
    # MAS_ADMIN_CLIENT_SECRET: ""
```

#### Using an access token instead of a password

By default, WorkAdventure logs in as `MATRIX_ADMIN_USER` with `MATRIX_ADMIN_PASSWORD` and caches the token it gets.
If you set `MATRIX_ADMIN_ACCESS_TOKEN`, WorkAdventure uses this token as is and never logs in. The password is then not needed.

If your Synapse delegates its authentication to the
[Matrix Authentication Service](https://element-hq.github.io/matrix-authentication-service/) (MAS),
password login is no longer available to WorkAdventure. Use such a token, or
[let WorkAdventure issue its own tokens](#letting-workadventure-issue-its-own-tokens-with-mas).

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
`MATRIX_ADMIN_ACCESS_TOKEN` and every Matrix call fails until you set a new token and restart.

#### Letting WorkAdventure issue its own tokens with MAS

With MAS, WorkAdventure can issue the tokens of `MATRIX_ADMIN_USER` itself, through the
[MAS Admin API](https://element-hq.github.io/matrix-authentication-service/topics/admin-api.html). Each token lasts one
day and WorkAdventure replaces it when it expires: there is no token to issue by hand or to renew.

In the MAS configuration, serve the Admin API on a listener that WorkAdventure can reach, and declare a client that is
allowed to use it. The client ID must be a [ULID](https://github.com/ulid/spec):

```yaml
http:
  listeners:
    # ... your public listener
    - name: internal
      resources:
        - name: adminapi
        # WorkAdventure also asks for its Admin API token here.
        - name: oauth
      binds:
        - address: "[::]:8081"
clients:
  - client_id: 01KDM4SPVSHER0ADM1NAP10001
    client_auth_method: client_secret_basic
    client_secret: "<a long random string>"
policy:
  data:
    admin_clients:
      - 01KDM4SPVSHER0ADM1NAP10001
```

Then set `MAS_ADMIN_API_URI` (`http://<mas host>:8081` here), `MAS_ADMIN_CLIENT_ID` and `MAS_ADMIN_CLIENT_SECRET`. They
take precedence over `MATRIX_ADMIN_ACCESS_TOKEN` and `MATRIX_ADMIN_PASSWORD`. The account `MATRIX_ADMIN_USER` must exist
in MAS: `mas-cli manage register-user --yes <admin user>` creates it.

> [!WARNING]
> Whoever holds this client's secret can act as any Matrix account. Give it to the `play` container only, and do not
> expose this listener to the internet.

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
