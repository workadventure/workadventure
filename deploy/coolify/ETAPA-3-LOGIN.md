# Etapa 3: login com Keycloak

Depois desta etapa, só entra quem você cadastrar no Keycloak. Não há autocadastro nem acesso anônimo.

## 1. Criar o Keycloak no Coolify
1. No projeto `workadventure`, **+ New** > **Docker Compose Empty** e cole `keycloak/docker-compose.yaml`.
2. Na linha `wa-kc-allow...sourcerange`, troque `127.0.0.1/32` pelo seu IP (`200.1.2.3/32`).
3. Preencha as variáveis de `keycloak/variaveis.env.example`. Deixe os campos de domínio vazios.
4. **Deploy**. A primeira subida leva alguns minutos.
5. `https://auth.work.solutionsti.com.br/realms/workadventure` deve mostrar um texto em JSON.

## 2. Administrador definitivo
Em `https://auth.work.solutionsti.com.br/admin`, entre com o usuário temporário. No realm **master**:
1. **Users** > **Add user**: seu usuário, e-mail, nome e sobrenome.
2. **Credentials** > **Set password** (desligue *Temporary*).
3. **Role mapping** > **Assign role** > filtre por realm roles > `admin`.
4. Em *Required user actions* do usuário, adicione **Configure OTP** (segundo fator no celular).
5. Saia, entre com o novo usuário e **apague o temporário**.

## 3. Envio de e-mail (Hostinger)
No realm **workadventure**: **Realm settings** > **Email**.
| Campo | Valor |
| --- | --- |
| From | a sua caixa (ex.: `nao-responda@solutionsti.com.br`) |
| Host | `smtp.hostinger.com` |
| Port | `465` |
| Encryption | SSL ligado |
| Authentication | ligada; usuário = a caixa; senha = a da caixa |

Salve e use **Test connection** (o teste vai para o e-mail do administrador logado).

## 4. Cadastrar as pessoas
No realm **workadventure**, para cada pessoa:
1. **Users** > **Add user**: e-mail (qualquer um), nome e sobrenome.
2. **Credentials** > **Credential reset** > ações **Update Password** e **Verify Email** > enviar. O link vale 3 dias.
3. Se for administrar o mapa: **Role mapping** > atribua `admin`.

## 5. Ligar o login no WorkAdventure
No recurso do WorkAdventure no Coolify, **não cole o arquivo inteiro de novo** (perderia o seu IP).
No serviço `play`, troque a linha `DISABLE_ANONYMOUS: "false"` por:
```yaml
      DISABLE_ANONYMOUS: "true"
      OPENID_CLIENT_ID: workadventure
      OPENID_CLIENT_SECRET: ${OPENID_CLIENT_SECRET}
      OPENID_CLIENT_ISSUER: https://auth.work.solutionsti.com.br/realms/workadventure
      OPENID_RP_INITIATED_LOGOUT: "true"
```
Acrescente a variável `OPENID_CLIENT_SECRET` (o mesmo valor do Keycloak) e faça **Redeploy**.

## 6. Testar (ainda com a restrição por IP)
- [x] Abrir o site em janela anônima leva à tela de login em português.
- [x] A tela não tem opção de se cadastrar.
- [x] Uma pessoa cadastrada entra no mapa.
- [x] Um e-mail não cadastrado não entra.
- [x] Sair e entrar de novo pede a senha.
- [x] "Esqueci a senha" envia o e-mail.

## 7. Retirar a restrição por IP (só se tudo acima passar)
No recurso do WorkAdventure, troque o conteúdo da linha `wa-allow...sourcerange` por `0.0.0.0/0,::/0` e faça Redeploy.
Mantenha a restrição da tela de administração do Keycloak.

## Desfazer
Volte `DISABLE_ANONYMOUS` para `"false"`, apague as linhas `OPENID_*` e restaure a restrição por IP. Redeploy.

## Limitação até a etapa 5
Desativar alguém no Keycloak impede novos logins, mas não derruba na hora uma sessão já aberta.
Para forçar: **Users** > a pessoa > **Sessions** > **Sign out**, e reinicie o `play` se for urgente.
