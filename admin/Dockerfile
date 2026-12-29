FROM node:24-alpine
WORKDIR /app
ENV NODE_ENV=production
# No dependencies to install: Node runs the TypeScript files directly.
COPY package.json ./
COPY src ./src
# The connected calendars: mount a volume here so they survive a new deployment.
RUN mkdir /data && chown node:node /data
USER node
EXPOSE 3000
HEALTHCHECK CMD wget -qO- http://127.0.0.1:3000/health || exit 1
CMD ["node", "src/server.ts"]
