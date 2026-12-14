package admin

import (
	"bytes"
	"context"
	"os"
	"testing"

	"github.com/workadventure/workadventure/server-go/internal/config"
)

func local(t *testing.T) *Local {
	t.Helper()
	l, err := NewLocal(&config.Config{StartRoomURL: "/_/global/maps.workadventu.re/starter/map.json", OpidWokaNamePolicy: "user_input", FrontEnv: config.FrontEnv{}})
	if err != nil {
		t.Fatal(err)
	}
	return l
}

// The woka and companion lists are copies of play/src/pusher/data (go:embed cannot reach outside the module).
func TestEmbeddedDataMatchesThePusher(t *testing.T) {
	for _, name := range []string{"woka.json", "companions.json"} {
		want, err := os.ReadFile("../../../play/src/pusher/data/" + name)
		if err != nil {
			t.Skip("pusher sources not available:", err)
		}
		got, _ := os.ReadFile("data/" + name)
		if !bytes.Equal(got, want) {
			t.Errorf("internal/admin/data/%s differs from play/src/pusher/data/%s: copy it again", name, name)
		}
	}
}

func TestMemberTextures(t *testing.T) {
	l := local(t)
	m, err := l.MemberData(context.Background(), MemberQuery{Identifier: "u", PlayURI: "http://play.test/_/global/maps.test/a.json", CharacterTextureIDs: []string{"male1"}})
	if err != nil || !m.IsCharacterTexturesValid || len(m.CharacterTextures) != 1 || m.World != "http://play.test" {
		t.Fatalf("got %+v %v", m, err)
	}
	m, _ = l.MemberData(context.Background(), MemberQuery{Identifier: "u", PlayURI: "http://play.test/_/g/m", CharacterTextureIDs: []string{"nope"}, CompanionTextureID: "nope"})
	if m.IsCharacterTexturesValid || m.IsCompanionTextureValid {
		t.Fatalf("unknown textures must be invalid: %+v", m)
	}
}

func TestMapDetails(t *testing.T) {
	l := local(t)
	d, _ := l.MapDetails(context.Background(), MapQuery{PlayURI: "http://play.test/_/global/maps.test/tests/E2E/empty.json"})
	if d.Raw["mapUrl"] != "http://maps.test/tests/E2E/empty.json" {
		t.Fatalf("got %v", d)
	}
	d, _ = l.MapDetails(context.Background(), MapQuery{PlayURI: "http://play.test/"})
	if d.Raw["redirectUrl"] != "http://play.test/_/global/maps.workadventu.re/starter/map.json" {
		t.Fatalf("got %v", d)
	}
	d, _ = l.MapDetails(context.Background(), MapQuery{PlayURI: "http://play.test/nope"})
	if d.Raw["code"] != "UNSUPPORTED_URL_FORMAT" {
		t.Fatalf("got %v", d)
	}
}

func TestTheRecordButtonFollowsTheRecordingSetup(t *testing.T) {
	l := local(t)
	d, _ := l.MapDetails(context.Background(), MapQuery{PlayURI: "http://play.test/_/global/maps.test/tests/E2E/empty.json"})
	if d.Raw["recording"].(map[string]any)["buttonState"] != "hidden" {
		t.Fatal("no S3 or no LiveKit: no button")
	}
	l.cfg.RecordingConfigured = true
	d, _ = l.MapDetails(context.Background(), MapQuery{PlayURI: "http://play.test/_/global/maps.test/tests/E2E/empty.json"})
	anonymous, _ := l.MemberData(context.Background(), MemberQuery{Identifier: "u", PlayURI: "http://play.test/_/global/maps.test/a.json"})
	logged, _ := l.MemberData(context.Background(), MemberQuery{Identifier: "u", PlayURI: "http://play.test/_/global/maps.test/a.json", AccessToken: "t"})
	if d.Raw["recording"].(map[string]any)["buttonState"] != "enabled" || anonymous.CanRecord || !logged.CanRecord {
		t.Fatalf("a logged user records once S3 and LiveKit are set: %v %v %v", d.Raw["recording"], anonymous.CanRecord, logged.CanRecord)
	}
}

// Without an admin, the room details carry BYPASS_APP as bypassApp, the name the front reads first (90ad896006).
func TestLocalRoomDetailsCarryBypassApp(t *testing.T) {
	l, err := NewLocal(&config.Config{BypassApp: true, FrontEnv: config.FrontEnv{}})
	if err != nil {
		t.Fatal(err)
	}
	d, err := l.mapDetails(MapQuery{PlayURI: "http://play.test/_/global/maps.test/a.json"})
	if err != nil || d["bypassApp"] != true {
		t.Fatalf("got %v %v", d["bypassApp"], err)
	}
	if _, ok := d["bypassPwa"]; ok {
		t.Fatal("bypassPwa is the former name: the admin may still send it, this server does not")
	}
}

// ONBOARDING_URL gives a self-hosted world its own tips and announcements: the room details name the file, and
// leave the key out without one, so that the front only shows the built-in ones (fc1c267bbe).
func TestLocalRoomDetailsNameTheOnboardingFile(t *testing.T) {
	q := MapQuery{PlayURI: "http://play.test/_/global/maps.test/a.json"}
	for _, u := range []string{"", "https://maps.test/onboarding.json"} {
		l, err := NewLocal(&config.Config{OnboardingURL: u, FrontEnv: config.FrontEnv{}})
		if err != nil {
			t.Fatal(err)
		}
		d, err := l.mapDetails(q)
		if err != nil {
			t.Fatal(err)
		}
		if got, ok := d["onboardingUrl"]; ok != (u != "") || (ok && got != u) {
			t.Errorf("ONBOARDING_URL=%q: onboardingUrl is %v (present: %v)", u, got, ok)
		}
	}
}

// A world without an admin has no icon of its own: its room details carry no metatags, or the desktop app would
// show the stock icon as the world's (468cf34f83). The page itself still gets the default tags.
func TestLocalRoomDetailsCarryNoDefaultMetaTags(t *testing.T) {
	d, err := local(t).mapDetails(MapQuery{PlayURI: "http://play.test/_/global/maps.test/a.json"})
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := d["metatags"]; ok {
		t.Fatalf("no metatags without an admin, got %v", d["metatags"])
	}
}
