"""Check that releases publish every image the chart and compose files pull, and that the Rust overlays keep every setting."""

import json
import re
from pathlib import Path
from shutil import which
from subprocess import check_output

import yaml


ROOT = Path(__file__).resolve().parents[2]
OWN_IMAGE = re.compile(r"(?:ghcr\.io/workadventure/|thecodingmachine/workadventure-)[\w-]+")
COMPOSE = ["docker-compose"] if which("docker-compose") else ["docker", "compose"]
SERVER_SOURCES = ROOT / "server-rust/crates/server/src"

DEV = ["docker-compose.yaml", "docker-compose.e2e.yml", "docker-compose.livekit.yaml", "docker-compose.server.yml"]
MAS = [*DEV, "docker-compose.mas.yaml", "docker-compose.server.mas.yml"]
PROD = ["docker-compose.prod.yaml", "tests/docker-compose.test.yaml", "tests/docker-compose.server.yaml"]


def pulled_images():
    """The default image repositories an operator gets from a release."""
    values = yaml.safe_load((ROOT / "contrib/helm/values.yaml").read_text())
    for name, component in values.items():
        image = component.get("image") if isinstance(component, dict) else None
        if isinstance(image, dict) and OWN_IMAGE.fullmatch(image.get("repository", "")):
            yield f"contrib/helm/values.yaml {name}", image["repository"]
    for path in PROD:
        for repository in OWN_IMAGE.findall((ROOT / "contrib/docker" / path).read_text()):
            yield f"contrib/docker/{path}", repository


def check_published_images():
    workflow = yaml.safe_load((ROOT / ".github/workflows/build-test-and-deploy.yml").read_text())
    published = {job["with"][key] for job in workflow["jobs"].values() if "dockerfile" in job.get("with", {})
                 for key in ("ghcr-image-name", "dockerio-image-name")}
    missing = sorted({f"{image} ({source})" for source, image in pulled_images() if image not in published})
    assert not missing, "no release job publishes: " + ", ".join(missing)
    print("release images passed")


def environment(service):
    entries = service.get("environment") or {}
    if isinstance(entries, dict):
        return entries
    return dict(entry.split("=", 1) if "=" in entry else (entry, None) for entry in entries)


def check_overlay(directory, files):
    command = [*COMPOSE, "--profile", "ts"]
    for file in files:
        command += ["-f", file]
    command += ["config", "--no-interpolate", "--format", "json"]
    services = json.loads(check_output(command, cwd=ROOT / directory))["services"]
    known = set(re.findall(r'"([A-Z][A-Z0-9_]+)"', "".join(p.read_text() for p in SERVER_SOURCES.rglob("*.rs"))))
    play = environment(services["play"])
    missing = [f"{key} ({role})" for role in ("back", "map-storage")
               for key, value in environment(services[role]).items() if value != "" and key in known and key not in play]
    assert not missing, f"{files[-1]}: play does not receive " + ", ".join(missing)
    print(f"{files[-1]} settings passed")


if __name__ == "__main__":
    failures = []
    for check, *arguments in [
        (check_published_images,),
        (check_overlay, ".", DEV),
        (check_overlay, ".", MAS),
        (check_overlay, "contrib/docker", PROD),
    ]:
        try:
            check(*arguments)
        except AssertionError as error:
            failures.append(str(error))
    if failures:
        raise SystemExit("\n".join(failures))
