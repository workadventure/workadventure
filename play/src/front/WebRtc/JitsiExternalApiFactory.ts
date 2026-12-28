class JitsiExternalApiFactory {
    private loadingPromise: Promise<void> | undefined;

    public getJitsiApiUrl(domain: string): string {
        if (!domain.startsWith("https://") && !domain.startsWith("http://")) {
            domain = "https://" + domain;
        }
        const url = new URL(domain);
        url.pathname = url.pathname.replace(/\/$/, "") + "/external_api.js";
        url.search = "";
        url.hash = "";
        return url.href;
    }

    public loadJitsiScript(domain: string): Promise<void> {
        if (this.loadingPromise) {
            return this.loadingPromise;
        }

        return (this.loadingPromise = new Promise<void>((resolve, reject) => {
            const jitsiScript = document.createElement("script");
            jitsiScript.src = this.getJitsiApiUrl(domain);
            jitsiScript.onload = () => {
                resolve();
            };
            jitsiScript.onerror = () => {
                jitsiScript.remove();
                this.loadingPromise = undefined;
                reject(new Error("Unable to load Jitsi external_api.js script."));
            };

            document.head.appendChild(jitsiScript);
        }));
    }
}

export const jitsiExternalApiFactory = new JitsiExternalApiFactory();
