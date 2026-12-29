# Etapa 6: Google Agenda

Faça na ordem. Até o passo 5, o sistema que está no ar não muda.

## 1. Google Cloud (https://console.cloud.google.com)
1. Crie um projeto, por exemplo `escritorio-virtual`.
2. **APIs e serviços** > **Biblioteca** > ative a **Google Calendar API**.
3. **Google Auth Platform** > **Branding**: nome do app e o seu e-mail de contato.
4. **Audience**: tipo **External**. Depois clique em **Publish app** (se ficar em *Testing*, cada pessoa precisa
   reconectar a cada 7 dias).
5. **Data Access** > adicione o escopo `.../auth/calendar.events.readonly`.
6. **Clients** > **Create client** > **Web application**. Em *Authorized redirect URIs*:
   `https://painel.work.solutionsti.com.br/agenda/callback`
7. Copie o **Client ID** e o **Client secret**.

Sem a verificação do Google, cada pessoa vê o aviso "app não verificado" ao conectar (**Avançado** > **Acessar**),
e há um limite de 100 usuários.

## 2. Imagem do WorkAdventure
O push para a branch `google-agenda` compila a imagem no GitHub (aba **Actions** do repositório; ative os
workflows do fork se o GitHub pedir). Depois, em **Packages** > `workadventure-play` > **Package settings**,
mude a visibilidade para **Public**, para a VPS conseguir baixar.

## 3. Painel (Coolify)
No recurso do painel:
1. **General**: troque a branch para `google-agenda`.
2. **Persistent Storage** > adicione um volume com destino `/data`. Sem ele, todos precisam reconectar a cada
   publicação.
3. **Environment Variables**, acrescente:
```
GOOGLE_CLIENT_ID=
GOOGLE_CLIENT_SECRET=
AGENDA_KEY=          # openssl rand -hex 32 (guarde: trocar obriga todos a reconectar)
```
4. **Redeploy** e confira que o painel continua abrindo.

## 4. Guardar a imagem atual (para desfazer)
A anterior é `thecodingmachine/workadventure-play:v1.36.1`.

## 5. WorkAdventure (Coolify)
No compose do recurso, **somente no serviço `play`**:
1. Troque a linha `image:` por `image: ghcr.io/solutionsti/workadventure-play:v1.36.1-agenda`
2. Em `environment:`, acrescente `AGENDA_URL: https://painel.work.solutionsti.com.br`
3. **Redeploy**.

## 6. Testar
- [ ] Menu de aplicativos > agenda > **Conectar Google Agenda** abre o Google e depois a confirmação.
- [ ] As reuniões dos próximos 7 dias aparecem.
- [ ] Durante uma reunião, o status fica "ocupado"; ao terminar, volta.
- [ ] Desmarcar a opção volta o status para online.
- [ ] **Desconectar** remove as reuniões.

## Desfazer
No serviço `play`, volte a linha `image:` para `thecodingmachine/workadventure-play:v1.36.1`, apague `AGENDA_URL`
e faça Redeploy.
