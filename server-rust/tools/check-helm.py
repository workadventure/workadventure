"""Render the locked WorkAdventure chart with Helm 3 and validate listener, storage and LiveKit wiring."""

import re
from base64 import b64decode
from itertools import product
from pathlib import Path
from subprocess import PIPE, CalledProcessError, check_output

import yaml


CHART = Path(__file__).resolve().parents[2] / "contrib/helm"
PREFIX = "probe-workadventure-"


def render(*, stderr=None, string_values=(), **options):
    values = {
        "mapstorage.secretEnv.AUTHENTICATION_PASSWORD": "fixture",
        # The Rust server needs a front source.
        "front.enabled": options.get("server.enabled", False),
        **options,
    }
    flags = ",".join(f"{key}={str(value).lower() if isinstance(value, bool) else value}" for key, value in values.items())
    command = ["helm", "template", "probe", str(CHART), "--set", flags]
    for value in string_values:
        command.extend(["--set-string", value])
    output = check_output(command, stderr=stderr)
    return {(d["kind"], d["metadata"]["name"]): d for d in yaml.safe_load_all(output) if d}


def check(rust, persistent, livekit):
    print(f"server={rust} persistent={persistent} livekit={livekit}", flush=True)
    values = {
        "server.enabled": rust,
        "mapstorage.persistence.enabled": persistent,
        "livekit.enabled": livekit != "off",
        "server.mapStoragePort": 18903,
        "mapstorage.service.port": 18907,
        "play.service.port": 18900,
        "play.service.wsPort": 18905,
        "play.extraVolumes[0].name": "extra",
        "play.extraVolumes[0].emptyDir.sizeLimit": "1Mi",
        "play.extraVolumeMounts[0].name": "extra",
        "play.extraVolumeMounts[0].mountPath": "/extra",
    }
    if livekit == "configured":
        values["back.secretEnv.LIVEKIT_API_KEY"] = "fixture"
        values["commonSecretEnv.LIVEKIT_API_SECRET"] = "x" * 36
    docs = render(**values)
    assert ("Service", PREFIX + "moderation") not in docs
    play = docs["Deployment", PREFIX + "play"]
    pod = play["spec"]["template"]["spec"]
    assert pod["volumes"][-1]["name"] == "extra"
    maps = play if rust else docs["Deployment", PREFIX + "mapstorage"]
    back = play if rust else docs["StatefulSet", PREFIX + "back"]
    env = {e["name"]: e for e in back["spec"]["template"]["spec"]["containers"][0]["env"]}
    for key in ("LIVEKIT_API_KEY", "LIVEKIT_API_SECRET"):
        if livekit == "generated":
            ref = env[key]["valueFrom"]["secretKeyRef"]
            secret = docs["Secret", ref["name"]]
            assert ref["key"] == key and key in (secret.get("stringData") or secret["data"])
        else:
            assert key not in env
    map_port = docs["Service", PREFIX + "mapstorage"]["spec"]["ports"][0]
    for role in ("play", "back"):
        config = docs["ConfigMap", PREFIX + "env-" + role]["data"]
        assert config["INTERNAL_MAP_STORAGE_URL"].endswith(f':{map_port["port"]}')
    if rust:
        ports = docs["Service", PREFIX + "play"]["spec"]["ports"]
        assert int(env["SERVER_HTTP_PORT"]["value"]) == ports[0]["port"] == 18900
        assert int(env["PUSHER_WS_PORT"]["value"]) == ports[1]["targetPort"] == 18905
        assert int(env["SERVER_MAP_STORAGE_PORT"]["value"]) == map_port["targetPort"] == 18903
    else:
        assert map_port["targetPort"] == "http"
    if persistent:
        assert maps["spec"]["strategy"]["type"] == "Recreate"
        storage = maps["spec"]["template"]["spec"]
        claim = docs["PersistentVolumeClaim", PREFIX + "mapstorage"]
        assert storage["volumes"][0]["persistentVolumeClaim"]["claimName"] == claim["metadata"]["name"]
        for container in (storage["initContainers"][0], storage["containers"][0]):
            assert {"name": "mapstorage", "mountPath": "/maps"} in container["volumeMounts"]
    else:
        assert ("PersistentVolumeClaim", PREFIX + "mapstorage") not in docs


def check_front(single_domain):
    print(f"server=True front=True singleDomain={single_domain}", flush=True)
    tag = "sha-" + "a" * 40
    docs = render(**{
        "appVersion": tag,
        "server.enabled": True,
        "front.enabled": True,
        "front.service.port": 18908,
        "play.service.port": 18900,
        "play.image.repository": "thecodingmachine/workadventure-server-rust",
        "play.env.API_VERSION_HASH": "abcdef12",
        "maps.enabled": True,
        "ingress.enabled": True,
        "singleDomain": single_domain,
    })
    for role in ("front", "play", "maps"):
        container = docs["Deployment", PREFIX + role]["spec"]["template"]["spec"]["containers"][0]
        assert container["image"].endswith(":" + tag), container["image"]
    env = docs["ConfigMap", PREFIX + "env-play"]["data"]
    assert env["API_VERSION_HASH"] == "abcdef12"
    service = docs["Service", PREFIX + "front"]["spec"]
    assert service["type"] == "ClusterIP" and service["ports"][0]["port"] == 18908
    assert env["ASSETS_INTERNAL_URL"] == f"http://{PREFIX}front:18908"
    if single_domain:
        assert "ASSETS_URL" not in env and ("Ingress", PREFIX + "front") not in docs
        paths = docs["Ingress", PREFIX + "path"]["spec"]["rules"][0]["http"]["paths"]
        api = next(p for p in paths if p["path"].startswith("/api"))
        assert api["backend"]["service"] == {"name": PREFIX + "play", "port": {"number": 18900}}
    else:
        host = docs["Ingress", PREFIX + "front"]["spec"]["rules"][0]["host"]
        assert env["ASSETS_URL"] == f"https://{host}"


def check_room_ingress():
    name = PREFIX + "room-api"
    protocol = "nginx.ingress.kubernetes.io/backend-protocol"
    read_timeout = "nginx.ingress.kubernetes.io/proxy-read-timeout"
    for single, enabled, rust in product((True, False), repeat=3):
        docs = render(**{
            "domainName": "example.test",
            "singleDomain": single,
            "server.enabled": rust,
            "ingress.enabled": True,
            "ingress.className": "common",
            "ingress.tls": True,
            "ingress.secretName": "wildcard",
            "play.ingress.className": "play",
            "play.ingress.roomApiEnabled": enabled,
            "play.ingress.roomApiDomainName": "rpc.example.test",
            "play.roomApiService.port": 18982,
        })
        assert ("Service", name) in docs
        assert (("Ingress", name) in docs) == enabled
        native = name + "-native"
        assert (("Ingress", native) in docs) == (enabled and single)
        if enabled and single:
            direct = docs["Ingress", native]
            annotations = direct["metadata"]["annotations"]
            assert annotations[protocol] == "GRPC"
            assert annotations[read_timeout] == "3600"
            assert "nginx.ingress.kubernetes.io/rewrite-target" not in annotations
            (rule,) = direct["spec"]["rules"]
            assert rule["host"] == "example.test"
            (method,) = rule["http"]["paths"]
            assert re.match(method["path"], "/roomApi.RoomApi/listenVariable")
            assert not re.match(method["path"], "/roomApiXRoomApi/listenVariable")
            assert method["backend"]["service"] == {"name": name, "port": {"number": 18982}}
        for (kind, resource), doc in docs.items():
            if kind != "Ingress" or resource in (name, native):
                continue
            assert name not in str(doc["spec"])
            assert protocol not in doc["metadata"].get("annotations", {})
            assert read_timeout not in doc["metadata"].get("annotations", {})
        if not enabled:
            continue
        ingress = docs["Ingress", name]
        annotations = ingress["metadata"]["annotations"]
        assert annotations[protocol] == "GRPC"
        assert annotations[read_timeout] == "3600"
        spec = ingress["spec"]
        assert spec["ingressClassName"] == ("common" if single else "play")
        (rule,) = spec["rules"]
        assert rule["host"] == ("example.test" if single else "rpc.example.test")
        assert spec["tls"] == [{"hosts": [rule["host"]], "secretName": "wildcard"}]
        (path,) = rule["http"]["paths"]
        assert path["backend"]["service"] == {"name": name, "port": {"number": 18982}}
        if single:
            method = "/roomApi.RoomApi/listenVariable"
            match = re.fullmatch(path["path"], "/room-api" + method)
            rewrite = annotations["nginx.ingress.kubernetes.io/rewrite-target"]
            assert match and rewrite.replace("$2", match.group(2)) == method
            assert not re.fullmatch(path["path"], "/room-api-other")
        else:
            assert path["path"] == "/" and path["pathType"] == "Prefix"
    for single in (True, False):
        docs = render(**{"singleDomain": single, "ingress.enabled": False, "play.ingress.enabled": False})
        assert ("Ingress", name) not in docs
        group = "annotationsPath" if single else "annotationsRoot"
        escaped = read_timeout.replace(".", r"\.")
        docs = render(
            string_values=[f"ingress.{group}.{escaped}=750"],
            **{"singleDomain": single, "ingress.enabled": True},
        )
        for route in ([name, name + "-native"] if single else [name]):
            assert docs["Ingress", route]["metadata"]["annotations"][read_timeout] == "750"
    print("Room API ingress isolation and method paths passed", flush=True)


def check_prefixes():
    def paths(doc):
        return doc["spec"]["rules"][0]["http"]["paths"]

    for rust, traefik in product((True, False), repeat=2):
        docs = render(**{
            "singleDomain": True,
            "server.enabled": rust,
            "ingress.enabled": True,
            "ingress.traefikStripPrefix": traefik,
            "ingress.annotationsPath.policy": "restricted",
        })
        stripped = docs["Ingress", PREFIX + "path"]
        maps = [p for (kind, _), doc in docs.items() if kind == "Ingress"
                for p in paths(doc) if p["path"].startswith("/map-storage")]
        assert len(maps) == (2 if traefik else 1)
        assert all((p in paths(stripped)) != rust for p in maps)
        assert all(p["backend"]["service"]["name"] == PREFIX + "mapstorage" for p in maps)
        if traefik:
            assert {(p["path"], p["pathType"]) for p in maps} == {
                ("/map-storage", "Exact"), ("/map-storage/", "Prefix"),
            }
        direct = [docs["Ingress", PREFIX + "room-api-native"]]
        if rust:
            if not traefik:
                assert re.match(maps[0]["path"], "/map-storage/map-storage/a.wam")
                assert not re.match(maps[0]["path"], "/map-storage-old/a.wam")
            direct.append(docs["Ingress", PREFIX + "mapstorage"])
        for doc in direct:
            annotations = doc["metadata"]["annotations"]
            assert annotations["policy"] == "restricted"
            assert "nginx.ingress.kubernetes.io/rewrite-target" not in annotations
        middleware = ("Middleware", PREFIX + "strip")
        assert (middleware in docs) == traefik
        if traefik:
            prefixes = docs[middleware]["spec"]["stripPrefix"]["prefixes"]
            assert set(prefixes) == {"/api", "/icon", "/room-api"} | (set() if rust else {"/map-storage"})
            key = "traefik.ingress.kubernetes.io/router.middlewares"
            for doc in (stripped, docs["Ingress", PREFIX + "room-api"]):
                assert doc["metadata"]["annotations"][key] == "default-" + PREFIX + "strip@kubernetescrd"
                for path in paths(doc):
                    assert path["path"].rstrip("/") in prefixes
                    assert path["pathType"] == ("Prefix" if path["path"].endswith("/") else "Exact")
            assert paths(docs["Ingress", PREFIX + "room-api"])[0]["path"] == "/room-api/"
            assert key not in docs["Ingress", PREFIX + "room-api-native"]["metadata"]["annotations"]
            assert paths(direct[0])[0]["path"] == "/roomApi.RoomApi/"


def check_service_names():
    boundary = "w" * 52
    names = set()
    for override in (boundary, boundary + "a", boundary + "b"):
        docs = render(**{
            "fullnameOverride": override,
            "server.enabled": True,
            "server.moderation.enabled": True,
            "server.moderation.routeRooms": True,
            "server.moderation.existingSecret": "peer-auth",
            "play.replicaCount": 2,
        })
        services = {name for kind, name in docs if kind == "Service"}
        assert all(len(name) <= 63 for name in services), services
        owner = next(doc["spec"] for (kind, name), doc in docs.items()
                     if kind == "StatefulSet" and name.endswith("-play"))
        discovery = owner["serviceName"]
        assert discovery in services
        env = owner["template"]["spec"]["containers"][0]["env"]
        assert next(e["value"] for e in env if e["name"] == "SERVER_MODERATION_SERVICE") == discovery
        if override == boundary:
            assert discovery == boundary + "-moderation"
        names.add(discovery)
    assert len(names) == 3


def check_moderation():
    values = {
        "server.enabled": True,
        "server.moderation.enabled": True,
        "server.moderation.existingSecret": "peer-auth",
        "play.externalSecretName": "admin-sockets",
        "play.replicaCount": 2,
        "play.roomApiService.port": 18982,
        "mapstorage.persistence.enabled": False,
        "ingress.enabled": True,
    }
    docs = render(**values)
    play = docs["Deployment", PREFIX + "play"]["spec"]
    container = play["template"]["spec"]["containers"][0]
    env = {e["name"]: e for e in container["env"]}
    assert play["strategy"]["type"] == "Recreate"
    assert env["SERVER_MODERATION_REPLICAS"]["value"] == str(play["replicas"]) == "2"
    assert env["SERVER_MODERATION_POD_IP"]["valueFrom"]["fieldRef"]["fieldPath"] == "status.podIP"
    assert env["SERVER_MODERATION_TOKEN"]["valueFrom"]["secretKeyRef"] == {
        "name": "peer-auth", "key": "SERVER_MODERATION_TOKEN",
    }
    for bans, announcements, events, maps, rooms in product((False, True), repeat=5):
        relay_values = {
            **values,
            "server.moderation.relayBans": bans,
            "server.moderation.relayAnnouncements": announcements,
            "server.moderation.relayAdminEvents": events,
            "server.moderation.relayMapChanges": maps,
            "server.moderation.routeRooms": rooms,
        }
        relay = render(**relay_values)
        kind = "StatefulSet" if rooms else "Deployment"
        workload = relay[kind, PREFIX + "play"]["spec"]
        if rooms:
            assert ("Deployment", PREFIX + "play") not in relay
            assert workload["serviceName"] == PREFIX + "moderation"
            assert workload["podManagementPolicy"] == "Parallel" and "strategy" not in workload
            assert workload["selector"]["matchLabels"] == relay["Service", PREFIX + "moderation"]["spec"]["selector"]
        relay_pod = workload["template"]["spec"]
        assert {"secretRef": {"name": "admin-sockets"}} in relay_pod["containers"][0]["envFrom"]
        entries = relay_pod["containers"][0]["env"]
        relay_env = {e["name"]: e for e in entries}
        assert len(relay_env) == len(entries)
        pod = relay_env["SERVER_ROOM_ROUTING_POD"]
        if rooms:
            assert pod["valueFrom"]["fieldRef"]["fieldPath"] == "metadata.name"
        else:
            assert pod["value"] == ""
        for key, enabled in [
            ("SERVER_MODERATION_BAN_TOKEN", bans),
            ("SERVER_ANNOUNCEMENT_TOKEN", announcements),
            ("SERVER_ADMIN_EVENT_TOKEN", events),
            ("SERVER_MAP_CHANGE_TOKEN", maps),
            ("SERVER_ROOM_ROUTING_TOKEN", rooms),
        ]:
            if enabled:
                assert relay_env[key]["valueFrom"]["secretKeyRef"] == {"name": "peer-auth", "key": key}
            else:
                assert relay_env[key]["value"] == ""
    name = env["SERVER_MODERATION_SERVICE"]["value"]
    service = docs["Service", name]["spec"]
    assert service["clusterIP"] == "None" and service["publishNotReadyAddresses"]
    assert service["selector"] == play["selector"]["matchLabels"]
    ports = {port["name"]: port["containerPort"] for port in container["ports"]}
    (port,) = service["ports"]
    assert port["port"] == ports[port["targetPort"]] == int(env["SERVER_MODERATION_PORT"]["value"]) == 50053
    (public,) = docs["Service", PREFIX + "room-api"]["spec"]["ports"]
    assert public["port"] == 18982 and ports[public["targetPort"]] == 50051
    assert all(name not in str(doc["spec"]) for (kind, _), doc in docs.items() if kind == "Ingress")
    relay_values = {**values, "server.moderation.relayBans": True}
    for key, value, message in [
        ("server.enabled", False, "requires server.enabled"),
        ("server.moderation.enabled", False, "relayBans requires"),
        ("play.autoscaling.enabled", True, "fixed positive"),
        ("play.replicaCount", 0, "fixed positive"),
        ("server.moderation.existingSecret", "", "existingSecret is required"),
        ("play.extraEnvVars[0].name", "SERVER_MODERATION_TOKEN", "overrides"),
        ("play.extraEnvVars[0].name", "SERVER_ROOM_ROUTING_TOKEN", "overrides"),
        ("mapstorage.extraEnvVars[0].name", 'SERVER_{{ "MAP_CHANGE" }}_TOKEN', "overrides"),
        ("back.extraEnvVars[0].name", 'SERVER_{{ "ADMIN_EVENT" }}_TOKEN', "overrides"),
        *((f"{component}.extraEnvVars[0].name", 'SERVER_{{ "ANNOUNCEMENT" }}_TOKEN', "overrides")
          for component in ("play", "back", "mapstorage")),
    ]:
        try:
            render(stderr=PIPE, **{**relay_values, key: value})
        except CalledProcessError as error:
            assert message in error.stderr.decode(), key
        else:
            raise AssertionError(f"accepted invalid moderation setting {key}")
    for option in ("relayAnnouncements", "relayAdminEvents", "relayMapChanges", "routeRooms"):
        try:
            render(stderr=PIPE, **{"server.enabled": True, f"server.moderation.{option}": True})
        except CalledProcessError as error:
            assert f"{option} requires" in error.stderr.decode()
        else:
            raise AssertionError(f"accepted {option} without moderation")
    print("moderation discovery and listener isolation passed")


def play_pod(docs):
    return docs["Deployment", PREFIX + "play"]["spec"]["template"]["spec"]


def inherited_env(docs):
    """What the play container gets from envFrom. Kubernetes keeps the last source of a duplicate key."""
    env = {}
    for source in play_pod(docs)["containers"][0]["envFrom"]:
        if "configMapRef" in source:
            env.update(docs.get(("ConfigMap", source["configMapRef"]["name"]), {"data": {}})["data"])
        else:
            data = docs["Secret", source["secretRef"]["name"]].get("data") or {}
            env.update({key: b64decode(value or "").decode() for key, value in data.items()})
    return env


def rejected(message, **options):
    try:
        render(stderr=PIPE, **options)
    except CalledProcessError as error:
        assert message in error.stderr.decode(), error.stderr.decode()
    else:
        raise AssertionError(f"accepted {options}")


def check_front_source():
    rust = {"server.enabled": True, "front.enabled": False}
    rejected("front.enabled", **rust)
    rejected("front.enabled", **rust, **{"play.env.ASSETS_INTERNAL_URL": ""})
    for source in (
        {"play.env.ASSETS_INTERNAL_URL": "http://front.test"},
        {"commonEnv.ASSETS_URL": "https://assets.test"},
        {"play.env.FRONT_ASSETS_DIRECTORY": "/front"},
        {"play.secretEnv.ASSETS_URL": "https://assets.test"},
        {"play.extraEnvVars[0].name": "ASSETS_URL", "play.extraEnvVars[0].value": "https://assets.test"},
        # The chart cannot read these.
        {"play.externalConfigMapName": "play-settings"},
        {"back.externalSecretName": "back-settings"},
    ):
        probe = play_pod(render(**rust, **source))["containers"][0]["readinessProbe"]
        assert probe["httpGet"]["path"] == "/ready", source
    typescript = play_pod(render())["containers"][0]["readinessProbe"]
    assert typescript["httpGet"]["path"] == "/ping"
    print("front source passed")


def check_server_env():
    rust = {"server.enabled": True}
    dsn = "https://key@sentry.test/1"
    for values in ("back.env", "back.secretEnv"):
        env = inherited_env(render(**rust, **{f"{values}.SENTRY_DSN": dsn}))
        assert env["SENTRY_DSN"] == dsn, f"{values}.SENTRY_DSN became {env['SENTRY_DSN']!r}"
    env = inherited_env(render(**rust, **{"back.secretEnv.AWS_ACCESS_KEY_ID": "back-key"}))
    assert env["AWS_ACCESS_KEY_ID"] == "back-key"
    env = inherited_env(render(**rust, **{"mapstorage.env.SENTRY_DSN": dsn, "mapstorage.env.S3_MAX_PARALLEL_REQUESTS": 0}))
    assert (env["SENTRY_DSN"], env["S3_MAX_PARALLEL_REQUESTS"], env["USE_DOMAIN_NAME_IN_PATH"]) == (dsn, "0", "false")
    separate = render(**{"back.env.SENTRY_DSN": dsn})
    assert separate["ConfigMap", PREFIX + "env-mapstorage"]["data"]["SENTRY_DSN"] == ""
    print("combined environment passed")


def volume(component, index, name, path, source="emptyDir.medium", value="Memory"):
    return {
        f"{component}.extraVolumes[{index}].name": name,
        f"{component}.extraVolumes[{index}].{source}": value,
        f"{component}.extraVolumeMounts[{index}].name": name,
        f"{component}.extraVolumeMounts[{index}].mountPath": path,
    }


def check_server_volumes():
    rust = {"server.enabled": True}
    claim = ("persistentVolumeClaim.claimName", "own-maps")
    own = {
        **volume("mapstorage", 0, "maps-data", "/data", *claim),
        **volume("back", 0, "back-ca", "/etc/back-ca", "secret.secretName", "ca"),
        **volume("play", 0, "extra", "/extra"),
    }
    docs = render(**rust, **own)
    pod = play_pod(docs)
    mounts = {m["name"]: m["mountPath"] for m in pod["containers"][0]["volumeMounts"]}
    assert mounts == {"maps-data": "/data", "back-ca": "/etc/back-ca", "extra": "/extra"}, mounts
    volumes = {v["name"]: v for v in pod["volumes"]}
    assert set(volumes) == set(mounts)
    assert volumes["maps-data"]["persistentVolumeClaim"] == {"claimName": "own-maps"}
    # Like the map-storage Deployment: two pods must not hold the maps claim during an upgrade.
    assert docs["Deployment", PREFIX + "play"]["spec"]["strategy"]["type"] == "Recreate"
    config_only = render(**rust, **volume("mapstorage", 0, "ca", "/etc/ca", "secret.secretName", "ca"))
    assert "strategy" not in config_only["Deployment", PREFIX + "play"]["spec"]

    shared = {**volume("back", 0, "ca", "/etc/ca"), **volume("mapstorage", 0, "ca", "/etc/ca")}
    pod = play_pod(render(**rust, **shared))
    assert [v["name"] for v in pod["volumes"]] == ["ca"] and len(pod["containers"][0]["volumeMounts"]) == 1
    rejected("extraVolumes", **rust, **{
        **volume("back", 0, "ca", "/etc/back"), **volume("play", 0, "ca", "/etc/play", "secret.secretName", "ca"),
    })
    rejected("extraVolumeMounts", **rust, **{**volume("back", 0, "a", "/etc/ca"), **volume("play", 0, "b", "/etc/ca")})

    separate = play_pod(render(**own))
    assert [v["name"] for v in separate["volumes"]] == ["extra"]
    print("combined volumes passed")


if __name__ == "__main__":
    check_front_source()
    check_server_env()
    check_server_volumes()
    check_prefixes()
    check_service_names()
    check_room_ingress()
    check_moderation()
    for single_domain in (True, False):
        check_front(single_domain)
    for case in product((True, False), (True, False), ("off", "generated", "configured")):
        check(*case)
    custom = render(**{
        "server.enabled": True,
        "mapstorage.persistence.enabled": True,
        "play.extraVolumes[0].name": "custom",
        "play.extraVolumes[0].persistentVolumeClaim.claimName": "existing",
        "play.extraVolumeMounts[0].name": "custom",
        "play.extraVolumeMounts[0].mountPath": "/maps",
    })
    pod = custom["Deployment", PREFIX + "play"]["spec"]["template"]["spec"]
    assert pod["containers"][0]["volumeMounts"] == [{"name": "custom", "mountPath": "/maps"}]
    assert "initContainers" not in pod
