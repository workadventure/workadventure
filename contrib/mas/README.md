# MAS in the local stack

`docker-compose.mas.yaml` runs the local stack with Matrix authentication delegated to
[MAS](https://element-hq.github.io/matrix-authentication-service/) (Matrix Authentication Service), the way production
will run once it is migrated. Without it, nothing changes: Synapse keeps its own OIDC login.

```bash
docker compose -f docker-compose.yaml -f docker-compose.mas.yaml up -d
```

What it changes:

- **MAS** listens on `http://auth.workadventure.localhost`, with its own PostgreSQL database (`mas-postgres`).
  The login, logout and refresh routes of `matrix.workadventure.localhost` are sent to MAS, everything else stays on
  Synapse. MAS signs people in through the OIDC mock (`config.yaml`, `upstream_oauth2`) and has no password login.
- **Synapse** uses `synapse/homeserver.mas.template.yaml`: no `oidc_providers`, no `jwt_config`, no registration and no
  guest access, since Synapse refuses to start with any of them while delegating to MAS. It also uses its own database,
  `synapse/homeserver-mas.db`, so the accounts of the default setup are left alone. Switching back is only a matter of
  starting without `docker-compose.mas.yaml`.
- **The pusher** no longer logs in with `MATRIX_ADMIN_PASSWORD`, which MAS does not accept. The `mas-init` service
  registers the `admin` account in MAS, and the pusher issues itself a token for that account through the MAS Admin API
  (`MAS_ADMIN_*` in `docker-compose.mas.yaml`), on a listener that Traefik does not expose.
- **The end-to-end tests** use a Synapse admin token that `mas-init` issues once for the `admin` account
  (`mas-cli manage issue-compatibility-token`) and keeps in the `mas-token` volume. To issue a new one, remove the
  volume.

Differences you will notice in the chat:

- The first time someone signs in, MAS shows an "Import your data / Create Account" page that creates their MAS
  account. The following sign-ins skip it.
- MAS would show a confirmation page ("Continue to http://play.workadventure.localhost/?") before going back to
  WorkAdventure. The `mas-templates` service (`templates.sh`) copies MAS's templates and makes that page submit itself
  when the login goes back to the pusher's `/matrix-callback`, so there is no extra click; any other redirect keeps the
  page. After a MAS upgrade, check that `pages/sso.html` still ends with `{% endblock content %}` and still has the
  "Continue" form first.
- MAS does not add a number to a username that is already taken, as Synapse does: a second account whose email has the
  same local part is refused with "User exists". The accounts of the OIDC mock all have distinct emails (`User1` is
  `user1@example.com`, `UserMatrix` is `john.doe@example.com`).
- The login token MAS gives back to WorkAdventure expires within a minute, sooner than Synapse's (2 minutes). In dev
  mode, the first load of the front can take longer than that in a fresh browser, and the chat then fails with
  "Login token expired": reload the page once the front is built.
