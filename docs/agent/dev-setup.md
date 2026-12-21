# Development Setup

## Initial setup
```bash
cp .env.template .env
npm install
npm run prepare
docker-compose up
```

## https (optional)

Safari needs it for the chat: since Synapse 1.141, the Matrix login sets `Secure` cookies, which Safari drops over http.

```bash
./contrib/dev-certs/generate.sh   # once per machine, needs mkcert
docker compose -f docker-compose.yaml -f docker-compose.https.yaml up -d
```

Then open `https://play.workadventure.localhost/`. http keeps working on port 80.
