"""Render the locked WorkAdventure chart with Helm 3 and validate listener, storage and LiveKit wiring."""

from itertools import product
from pathlib import Path
from subprocess import check_output

import yaml


CHART = Path(__file__).resolve().parents[2] / "contrib/helm"
PREFIX = "probe-workadventure-"


def render(**options):
    values = {"mapstorage.secretEnv.AUTHENTICATION_PASSWORD": "fixture", **options}
    flags = ",".join(f"{key}={str(value).lower() if isinstance(value, bool) else value}" for key, value in values.items())
    output = check_output(["helm", "template", "probe", str(CHART), "--set", flags])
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


if __name__ == "__main__":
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
