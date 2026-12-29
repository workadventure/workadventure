# Publicar em work.solutionsti.com.br (etapa 2)

Versão: WorkAdventure v1.36.1 (imagens oficiais). Ainda não há login: o acesso é restrito por IP.

## Antes
- Confirme a renovação da VPS (aparecia com expiração em 12/01/2027).
- Faça um snapshot da VPS no painel da Hostinger.

## 1. DNS
Nada a criar: o coringa `*.solutionsti.com.br` já responde pelos três endereços com `187.127.14.213`
(`work`, `livekit.work` e `turn.work`).
Não crie um registro só para `work`: o coringa deixaria de valer para `livekit.work` e `turn.work`.
Se um dia criar, crie os três. Confira também que não existe registro coringa AAAA (IPv6).

## 2. Swap de 4 GB (na VPS)
```bash
swapon --show                       # se já mostrar algo, pule esta etapa
sudo fallocate -l 4G /swapfile
sudo chmod 600 /swapfile
sudo mkswap /swapfile
sudo swapon /swapfile
echo '/swapfile none swap sw 0 0' | sudo tee -a /etc/fstab
```

## 3. Firewall
Não ative o `ufw`. Se houver firewall no painel da Hostinger, libere:
80/tcp, 443/tcp, 3478/tcp, 3478/udp, 7881/tcp, 7882/udp, 49160-49200/udp.

## 4. Coolify
1. Crie um projeto novo (ex.: `workadventure`), separado dos outros.
2. Adicione um recurso **Docker Compose Empty** e cole o `docker-compose.yaml`.
3. No arquivo, na linha `wa-allow...sourcerange`, troque `127.0.0.1/32` pelos IPs de quem vai testar
   (cada pessoa vê o seu IPv4 em https://api.ipify.org), no formato `200.1.2.3/32`.
4. Em **Environment Variables**, preencha conforme `variaveis.env.example`.
5. Deixe os campos de domínio dos serviços **vazios** (as regras já estão no arquivo).
6. **Deploy**.

## 5. Teste
- [x] `https://work.solutionsti.com.br` abre com cadeado.
- [x] Pelo 4G do celular (IP não liberado), o site responde "Forbidden".
- [x] Duas pessoas de redes diferentes se aproximam e têm áudio e vídeo.
- [x] Compartilhamento de tela funciona.
- [x] `https://livekit.work.solutionsti.com.br` responde `OK`.
- [x] CRM, n8n e os demais sistemas continuam funcionando.

O LiveKit só entra com **mais de 4 pessoas** na mesma conversa. Com 3 usuários ele não é exercitado.
Para testar, abra mais janelas anônimas até juntar 5 avatares.

## Desfazer
No Coolify, pare o recurso `workadventure` (ou apague, o que também pode remover os dados dele).
Os outros sistemas não são alterados. Para remover o swap:
`sudo swapoff /swapfile && sudo rm /swapfile` e apague a linha em `/etc/fstab`.

## Limitações conhecidas desta etapa
- A restrição por IP é provisória, não é segurança definitiva: uma conexão feita direto pelo IPv6 da VPS
  pode aparecer como rede interna e passar. Não coloque dados sensíveis antes da etapa 5.
- O Coturn está sem TLS (porta 5349). Redes que só liberam a porta 443 podem ficar sem vídeo em
  conversas de até 4 pessoas. O TLS exige um certificado para o Coturn e pode ser feito depois.
- Se o IP de alguém mudar, atualize a linha da restrição e publique de novo.
