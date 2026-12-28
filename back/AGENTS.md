# AGENTS.md - back/

Backend API (gRPC + HTTP).

## Prerequisite

Install the dependencies once, from the root of the repository: `npm install`.

The backend imports generated protobuf code (`libs/messages/src/ts-proto-generated/`). If it is missing or protobufs
changed, from the root:

```bash
cd messages
npm install
npm run ts-proto
```

To run the backend, start the whole application: see `../docs/agent/dev-setup.md`.

## Common commands

```bash
cd back

npm run typecheck
npm run lint-fix
npm run pretty
npm test
# Test only one file
npm test -- --run tests/CommunicationManager.test.ts
```

## Related guides

- `../docs/agent/testing-vitest.md`
- `../docs/agent/typescript-style.md`
- `../docs/agent/error-handling.md`
