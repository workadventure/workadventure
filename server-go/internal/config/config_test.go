package config

import (
	"encoding/json"
	"maps"
	"net/netip"
	"os"
	"regexp"
	"strings"
	"testing"
	"time"
)

func TestDefaults(t *testing.T) {
	c, err := parse(map[string]string{"SECRET_KEY": "s"})
	if err != nil {
		t.Fatal(err)
	}
	if c.HTTPPort != 3000 || c.GroupRadius != 48 || c.MinimumDistance != 64 || c.MaxPerGroup != 4 {
		t.Fatalf("unexpected defaults: %+v", c)
	}
	if c.ClientDisconnectRetention != 30*time.Second || c.SocketIdleTimer != 120*time.Second {
		t.Fatalf("unexpected durations: %v %v", c.ClientDisconnectRetention, c.SocketIdleTimer)
	}
	if c.ResumeBufferBudget != 256<<20 {
		t.Fatalf("unexpected resume budget: %d", c.ResumeBufferBudget)
	}
	env := envMap(t, c.FrontEnv)
	if _, ok := env["ADMIN_URL"]; ok {
		t.Fatal("unset optional variables must be left out of window.env")
	}
	if env["ENABLE_CHAT"] != true {
		t.Fatalf("unexpected front env: %v", c.FrontEnv)
	}
	// The front no longer reads NODE_ENV (94fd550008): the server's mode is none of its business.
	if _, ok := env["NODE_ENV"]; ok {
		t.Fatal("NODE_ENV is not sent to the front")
	}
}

// The proxies trusted with X-Forwarded-For are the private ranges unless TRUSTED_PROXIES says otherwise.
func TestTrustedProxies(t *testing.T) {
	c, err := parse(map[string]string{"SECRET_KEY": "s"})
	if err != nil || len(c.TrustedProxies) != 6 || !c.TrustedProxies[3].Contains(netip.MustParseAddr("172.18.0.4")) {
		t.Fatalf("default trusted proxies: %v %v", c.TrustedProxies, err)
	}
	if c, err = parse(map[string]string{"SECRET_KEY": "s", "TRUSTED_PROXIES": "203.0.113.0/24, 2001:db8::/32"}); err != nil || len(c.TrustedProxies) != 2 {
		t.Fatalf("trusted proxies: %v %v", c.TrustedProxies, err)
	}
	if _, err = parse(map[string]string{"SECRET_KEY": "s", "TRUSTED_PROXIES": "10.0.0.1"}); err == nil || !strings.Contains(err.Error(), "TRUSTED_PROXIES") {
		t.Fatalf("a range is expected: %v", err)
	}
}

func TestInvalidValuesAreFatal(t *testing.T) {
	_, err := parse(map[string]string{"SECRET_KEY": "s", "ENABLE_CHAT": "yes", "MAX_PER_GROUP": "-1"})
	if err == nil || !strings.Contains(err.Error(), "ENABLE_CHAT") || !strings.Contains(err.Error(), "MAX_PER_GROUP") {
		t.Fatalf("expected both errors, got %v", err)
	}
	if _, err := parse(map[string]string{}); err == nil {
		t.Fatal("SECRET_KEY is required")
	}
}

func TestPrometheusPortEqualToHTTPPortMeansMainPort(t *testing.T) {
	c, err := parse(map[string]string{"SECRET_KEY": "s", "PROMETHEUS_PORT": "3000"})
	if err != nil || c.PrometheusPort != 0 {
		t.Fatalf("got %v %v", c, err)
	}
}

// Every required key of the front's FrontConfigurationInterface must be in window.env: the front reads it without a
// fallback (PROXIMITY_FILE_TRANSFER_MAX_USERS undefined disabled the proximity file button).
func TestTheFrontEnvHasEveryRequiredKeyOfTheTSInterface(t *testing.T) {
	src, err := os.ReadFile("../../../play/src/common/FrontConfigurationInterface.ts")
	if err != nil {
		t.Skip("no TS interface next to this checkout")
	}
	c, err := parse(map[string]string{"SECRET_KEY": "s"})
	if err != nil {
		t.Fatal(err)
	}
	keys := regexp.MustCompile(`(?m)^    ([A-Z][A-Z0-9_]*): (.*);$`).FindAllSubmatch(src, -1)
	if len(keys) < 50 {
		t.Fatalf("only %d keys read: the interface changed shape", len(keys))
	}
	for _, k := range keys {
		if strings.Contains(string(k[2]), "undefined") {
			continue // may be left out, as the pusher does when unset
		}
		if _, ok := envMap(t, c.FrontEnv)[string(k[1])]; !ok {
			t.Errorf("%s is missing from window.env", k[1])
		}
	}
}

func TestTheJSONBodyLimitReadsLikeTheBytesPackage(t *testing.T) {
	for v, want := range map[string]int64{"": 100 << 20, "100mb": 100 << 20, "1.5GB": 3 << 29, "2048": 2048, "10 kb": 10 << 10} {
		c, err := parse(map[string]string{"SECRET_KEY": "s", "BODY_PARSER_JSON_SIZE_LIMIT": v})
		if err != nil || c.MapStorage.JSONLimit != want {
			t.Errorf("%q: %v %v", v, c, err)
		}
	}
	if _, err := parse(map[string]string{"SECRET_KEY": "s", "BODY_PARSER_JSON_SIZE_LIMIT": "lots"}); err == nil {
		t.Fatal("an unreadable size is refused")
	}
}

// envMap is window.env as the page holds it.
func envMap(t *testing.T, env FrontEnv) map[string]any {
	t.Helper()
	b, err := json.Marshal(env)
	if err != nil {
		t.Fatal(err)
	}
	var m map[string]any
	_ = json.Unmarshal(b, &m)
	return m
}

// The uploader is gone (TS master removed it): the front no longer gets an UPLOADER_URL to call.
func TestTheFrontGetsNoUploaderURL(t *testing.T) {
	b, err := json.Marshal(FrontEnv{})
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(b), "UPLOADER_URL") {
		t.Fatalf("the front env still announces an uploader: %s", b)
	}
}

// BYPASS_APP took over from BYPASS_PWA (90ad896006): the old name is read only when the new one is not set, and the
// front only gets the new one.
func TestBypassAppFallsBackToItsFormerName(t *testing.T) {
	for _, tc := range []struct {
		env  map[string]string
		want bool
	}{
		{map[string]string{}, false},
		{map[string]string{"BYPASS_PWA": "true"}, true},
		{map[string]string{"BYPASS_APP": "true"}, true},
		{map[string]string{"BYPASS_APP": "false", "BYPASS_PWA": "true"}, false},
		{map[string]string{"BYPASS_APP": "", "BYPASS_PWA": "true"}, true},
	} {
		tc.env["SECRET_KEY"] = "s"
		c, err := parse(tc.env)
		if err != nil {
			t.Fatal(err)
		}
		env := envMap(t, c.FrontEnv)
		if c.BypassApp != tc.want || env["BYPASS_APP"] != tc.want {
			t.Errorf("%v: BypassApp %v, window.env %v, want %v", tc.env, c.BypassApp, env["BYPASS_APP"], tc.want)
		}
		if _, ok := env["BYPASS_PWA"]; ok {
			t.Errorf("%v: the front no longer reads BYPASS_PWA", tc.env)
		}
	}
}

// The front waits ONBOARDING_START_DELAY seconds in a world before a tip starts by itself (40546607b4): 30 by
// default, 0 on a test stack.
func TestTheFrontGetsTheOnboardingStartDelay(t *testing.T) {
	for value, want := range map[string]float64{"": 30, "0": 0, "45": 45} {
		c, err := parse(map[string]string{"SECRET_KEY": "s", "ONBOARDING_START_DELAY": value})
		if err != nil {
			t.Fatal(err)
		}
		if got := envMap(t, c.FrontEnv)["ONBOARDING_START_DELAY"]; got != want {
			t.Errorf("ONBOARDING_START_DELAY=%q: window.env has %v, want %v", value, got, want)
		}
	}
	if _, err := parse(map[string]string{"SECRET_KEY": "s", "ONBOARDING_START_DELAY": "soon"}); err == nil {
		t.Error("a delay that is not a number must be refused at startup")
	}
}

// The Matrix chat is on with the admin's access token as well as with its password (003064ecb1).
func TestMatrixIsEnabledByATokenOrAPassword(t *testing.T) {
	base := map[string]string{"SECRET_KEY": "s", "MATRIX_PUBLIC_URI": "http://m", "MATRIX_API_URI": "http://m", "MATRIX_ADMIN_USER": "admin", "MATRIX_DOMAIN": "d"}
	for secret, want := range map[string]bool{"": false, "MATRIX_ADMIN_PASSWORD": true, "MATRIX_ADMIN_ACCESS_TOKEN": true} {
		env := maps.Clone(base)
		if secret != "" {
			env[secret] = "x"
		}
		c, err := parse(env)
		if err != nil {
			t.Fatal(err)
		}
		if c.MatrixEnabled != want {
			t.Errorf("with %q: MatrixEnabled is %v", secret, c.MatrixEnabled)
		}
	}
}

// 626f8b7e5d: the Login button asks the provider again, with the prompt it supports, added to OPENID_PROMPT.
func TestTheLoginButtonPromptDependsOnTheProvider(t *testing.T) {
	for _, c := range []struct{ prompt, button, issuer, want string }{
		{"", "", "https://keycloak.test/realms/wa", "login"},
		{"", "", "https://accounts.google.com", "select_account"},
		{"", "", "https://login.microsoftonline.com/tenant/v2.0", "select_account"},
		{"consent", "", "https://keycloak.test", "consent login"},
		{"login", "", "https://keycloak.test", "login"},
		{"", "none", "https://accounts.google.com", "none"},
	} {
		env := map[string]string{"SECRET_KEY": "s", "PUSHER_URL": "http://p", "OPENID_CLIENT_ID": "c", "OPENID_CLIENT_ISSUER": c.issuer,
			"OPENID_PROMPT": c.prompt, "OPENID_LOGIN_BUTTON_PROMPT": c.button}
		if cfg, err := parse(env); err != nil || cfg.OpenID.LoginButtonPrompt != c.want {
			t.Errorf("%+v: %q %v", c, cfg.OpenID.LoginButtonPrompt, err)
		}
	}
}
