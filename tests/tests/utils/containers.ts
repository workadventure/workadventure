import { fileURLToPath } from "url";
import { execFileSync, execSync } from "child_process";
import type { APIRequestContext, APIResponse } from "@playwright/test";
import Dockerode from "dockerode";
import { play_url } from "./urls";

/**
 * Execute Docker compose, passing the correct host directory
 */
export function dockerCompose(command: string) {
    if (process.env.DEV_STACK) {
        // dev/ socle: docker-compose.yaml is the regular stack, not the one under test.
        throw new Error(`docker compose ${command}: not available against the dev/ stack ${process.env.DEV_STACK}`);
    }
    let param = "";
    const overrideDockerCompose = process.env.OVERRIDE_DOCKER_COMPOSE;

    if (overrideDockerCompose) {
        param += " -f " + overrideDockerCompose;
    }

    return execSync("docker compose -f docker-compose.yaml " + param + " " + command, {
        cwd: fileURLToPath(new URL("../../../", import.meta.url)),
    });
}

/**
 * Returns a container ID based on the container name.
 */
export async function findContainer(name: string): Promise<Dockerode.ContainerInfo> {
    const docker = new Dockerode();

    const containers = await docker.listContainers();

    const foundContainer = containers.find(
        (container) =>
            container.State === "running" && container.Names.find((containerName) => containerName.includes(name)),
    );

    if (foundContainer === undefined) {
        throw new Error('Could not find a running container whose name contains "' + name + '"');
    }

    return foundContainer;
}

export async function stopContainer(container: Dockerode.ContainerInfo): Promise<void> {
    const docker = new Dockerode();

    await docker.getContainer(container.Id).stop();
}

export async function startContainer(container: Dockerode.ContainerInfo): Promise<void> {
    const docker = new Dockerode();

    await docker.getContainer(container.Id).start();
}

/**
 * dev/ socle (`eval "$(dev/dev env <stack>)"`): restart the stack's own containers. The socle's Traefik serves
 * every stack, so it is touched only when DEV_TRAEFIK names it, with no other stack under test.
 */
function devTraefik(action: "stop" | "start" | "restart"): boolean {
    if (!process.env.DEV_STACK) {
        return false;
    }
    if (!process.env.DEV_TRAEFIK) {
        throw new Error(
            "The socle's Traefik serves every stack: set DEV_TRAEFIK only when no other stack is under test",
        );
    }
    execSync(`docker ${action} ${process.env.DEV_TRAEFIK}`);
    return true;
}

function backService(): "play" | "back" {
    const files = process.env.OVERRIDE_DOCKER_COMPOSE?.split(/\s+/) ?? [];
    return files.some((file) => file.split("/").pop() === "docker-compose.server.yml") ? "play" : "back";
}

/** Resolve the service in the same Compose project and overrides used for the restart. */
export function composeContainerId(service: "play" | "back" | "redis"): string {
    const target = service === "back" ? backService() : service;
    const id = dockerCompose(`ps -q ${target}`).toString().trim();
    if (!/^[a-f0-9]{12,64}$/.test(id)) {
        throw new Error(`Expected one running ${target} container in the test stack`);
    }
    return id;
}

/** The room actor can serve pending writes from memory while Redis is still reconnecting. */
export function readStoredRoomVariable(room: string, name: string): string {
    const redis = composeContainerId("redis");
    return execFileSync("docker", ["exec", redis, "redis-cli", "--raw", "HGET", room, name], {
        encoding: "utf8",
    }).trimEnd();
}

export async function rebootBack(): Promise<void> {
    if (process.env.DEV_REBOOT_BACK) {
        execSync(process.env.DEV_REBOOT_BACK);
        return;
    }
    dockerCompose(`up --force-recreate -d --wait ${backService()}`);
}

export function rebootTraefik(): void {
    if (!devTraefik("restart")) {
        dockerCompose("up --force-recreate -d reverse-proxy");
    }
}

export function stopTraefik(): void {
    if (!devTraefik("stop")) {
        dockerCompose("stop reverse-proxy");
    }
}

export function startTraefik(): void {
    if (!devTraefik("start")) {
        dockerCompose("start reverse-proxy");
    }
}

export async function rebootPlay(request: APIRequestContext): Promise<void> {
    if (process.env.DEV_REBOOT_PLAY) {
        execSync(process.env.DEV_REBOOT_PLAY);
    } else {
        dockerCompose("up --force-recreate -d play");
    }
    let response: APIResponse;
    do {
        // wait for 1 second
        // eslint-disable-next-line no-promise-executor-return
        await new Promise((resolve) => setTimeout(resolve, 1000));
        const targetUrl = new URL("ping", play_url).toString();
        response = await request.get(targetUrl);
    } while (!response.ok());
}

export function upPlay(): void {
    dockerCompose("up -d play");
}

export function upMapStorage(): void {
    dockerCompose("up -d map-storage");
}

/*export async function gotoWait200(page: Page, url: string): Promise<void> {
  // eslint-disable-next-line no-constant-condition
  while (true) {
    const targetUrl = new URL(url, play_url).toString();
    const response = await page.goto(targetUrl);
    // Because we just rebooted play, we might get HTTP 502 errors from Traefik.
    // Let's wait for a correct answer.
    if (response.ok()) {
      break;
    }
    // eslint-disable-next-line playwright/no-wait-for-timeout
    await page.waitForTimeout(1_000);
  }
}*/

export async function stopPlay(): Promise<void> {
    dockerCompose("stop play");
}

/*export async function stopEjabberd(): Promise<void> {
  dockerCompose("stop ejabberd");
}

export async function rebootEjabberd(): Promise<void> {
  dockerCompose("up --force-recreate -d ejabberd");
}*/

export async function resetRedis(): Promise<void> {
    dockerCompose("stop redis");
    dockerCompose("rm -f redis");
    dockerCompose("up --force-recreate -d redis");
}

export function stopRedis(): void {
    dockerCompose("stop redis");
}

export function startRedis(): void {
    dockerCompose("start redis");
}

// create function to check that "play", "back", "chat", "map-storage" services are up and running
export function checkMapStorageService(): boolean {
    console.log("Checking map storage services", dockerCompose("logs --tail=1000 map-storage").toString());
    const isUp = dockerCompose("logs --tail=1000 map-storage").indexOf("Application is running") !== -1;
    if (!isUp) upMapStorage();
    return dockerCompose("logs --tail=1000 map-storage").indexOf("Application is running") !== -1;
}

// create function to check that "play", "back", "chat", "map-storage" services are up and running
export function checkMapPlayService(): boolean {
    console.log("Checking play services", dockerCompose("logs --tail=1000 play").toString());
    const isUp =
        dockerCompose("logs --tail=1000 play").indexOf("WorkAdventure Pusher started on port") !== -1 &&
        dockerCompose("logs --tail=1000 play").indexOf("RoomAPI starting on port") !== -1;
    if (!isUp) upPlay();
    return isUp;
}
