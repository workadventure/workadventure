package core

import (
	"strings"
	"testing"

	"github.com/workadventure/workadventure/server-go/internal/spacestate"
)

func stroke(id, author string) spacestate.ScreenAnnotationElement {
	return spacestate.ScreenAnnotationElement{ID: id, AuthorUserID: author, Tool: "pen", Color: "#f00", Width: 0.01,
		Points: []spacestate.ScreenAnnotationElementPointsElem{{X: 0.1, Y: 0.2}, {X: 0.3, Y: 0.4}}}
}

// The screenAnnotation E2E: the presenter draws, the viewer gets it; the viewer draws only once allowed; each erases
// their own; everything goes away with the share.
func TestScreenAnnotations(t *testing.T) {
	sp := NewSpace(SpaceKey{"http://play.test", "bubble"})
	defer sp.Stop()
	alice, bob := &recorder{}, &recorder{}
	joinSpace(t, sp, alice, "alice")
	joinSpace(t, sp, bob, "bob")
	if query(t, sp, "alice", UpsertScreenAnnotation{Target: "alice", Element: stroke("s1", "alice")}) == nil {
		t.Fatal("nothing is drawn on a screen that is not shared")
	}
	_ = sp.UpdateUser(ctx, "alice", SpaceUser{ScreenSharingState: true}, []string{"screenSharingState"})
	syncSpace(t, sp)
	if err := query(t, sp, "alice", UpsertScreenAnnotation{Target: "alice", Element: stroke("s1", "bob")}); err != nil {
		t.Fatal(err)
	}
	if p := lastPatch(t, bob); !strings.Contains(p, `"path":"/annotations"`) || !strings.Contains(p, `"authorUserId":"alice"`) {
		t.Fatalf("the viewer gets the stroke, its author being the sender: %s", p)
	}
	if query(t, sp, "bob", UpsertScreenAnnotation{Target: "alice", Element: stroke("s2", "bob")}) == nil {
		t.Fatal("the viewer draws only once allowed")
	}
	if err := query(t, sp, "alice", SetScreenAnnotationOthersAllowed{Allowed: true}); err != nil {
		t.Fatal(err)
	}
	if err := query(t, sp, "bob", UpsertScreenAnnotation{Target: "alice", Element: stroke("s2", "bob")}); err != nil {
		t.Fatal(err)
	}
	if query(t, sp, "bob", UpsertScreenAnnotation{Target: "alice", Element: stroke("s1", "bob")}) == nil {
		t.Fatal("only the author changes an element")
	}
	if query(t, sp, "bob", RemoveScreenAnnotation{Target: "alice", ElementID: "s1"}) == nil {
		t.Fatal("the viewer erases only their own")
	}
	bad := stroke("s3", "bob")
	bad.Width = 1
	if query(t, sp, "bob", UpsertScreenAnnotation{Target: "alice", Element: bad}) == nil {
		t.Fatal("the schema's limits apply")
	}
	if err := query(t, sp, "bob", RemoveScreenAnnotation{Target: "alice", ElementID: "s2"}); err != nil {
		t.Fatal(err)
	}
	_ = sp.UpdateUser(ctx, "alice", SpaceUser{ScreenSharingState: false}, []string{"screenSharingState"})
	syncSpace(t, sp)
	if p := lastPatch(t, bob); p != `[{"op":"remove","path":"/annotations"}]` {
		t.Fatalf("everything goes away with the share: %s", p)
	}
}
