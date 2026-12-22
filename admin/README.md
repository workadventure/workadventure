# Painel de cadastro

Tela para convidar, desativar e definir o perfil das pessoas. Os usuários ficam no Keycloak; o painel não tem banco.

Testes: `npm test`. Verificação de tipos: `npm install && npm run typecheck`.

## Publicar

### 1. Keycloak (realm `workadventure`)
1. **Clients** > **Import client**: escolha `painel-client.json` e salve.
2. No cliente `painel`, aba **Service accounts roles** > **Assign role** (client roles): de `realm-management`,
   marque `manage-users`, `view-users` e `query-users`. Nada além disso.
3. Aba **Credentials**: copie o **Client secret** (é o `CLIENT_SECRET`).

### 2. Liberar só a API de usuários
No Coolify, no recurso do Keycloak, troque a linha da regra `wa-kc-admin` pela de
`deploy/coolify/keycloak/docker-compose.yaml` e faça **Redeploy**.
A tela de administração continua restrita ao seu IP. A API de usuários passa a responder à internet, mas só com
uma credencial válida.

### 3. Aplicação no Coolify
No projeto `workadventure`: **+ New** > **Public Repository**.
| Campo | Valor |
| --- | --- |
| Repositório | o seu fork no GitHub, na branch com o painel |
| Build Pack | Dockerfile |
| Base Directory | `/admin` |
| Domains | `https://painel.work.solutionsti.com.br` |
| Ports Exposes | `3000` |

Variáveis:
```
PANEL_URL=https://painel.work.solutionsti.com.br
WORLD_URL=https://work.solutionsti.com.br
KEYCLOAK_URL=https://auth.work.solutionsti.com.br
CLIENT_SECRET=      # do passo 1
SESSION_SECRET=     # openssl rand -hex 32
```

### 4. Testar
- [ ] Entrar com um administrador mostra a lista; um colaborador recebe "Sem permissão".
- [ ] Convidar uma pessoa envia o e-mail, e ela entra no mapa.
- [ ] Desativar essa pessoa impede um novo login.

## Google Agenda
Com `GOOGLE_CLIENT_ID` definido, o mesmo serviço atende o módulo de agenda em `/agenda`. Veja
`deploy/coolify/ETAPA-6-AGENDA.md`.

## Desfazer
Apague a aplicação no Coolify, o cliente `painel` no Keycloak e volte a regra `wa-kc-admin` anterior.
