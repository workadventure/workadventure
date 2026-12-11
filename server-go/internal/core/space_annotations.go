package core

import (
	"errors"
	"fmt"
	"maps"
	"slices"

	"github.com/workadventure/workadventure/server-go/internal/spacestate"
)

// Screen-share annotations (ScreenAnnotationManager of the back): per user sharing their screen, whether the others
// may draw on it, and the finished elements drawn on it. The element being drawn only travels as a public event.
// Everything drawn on a share goes away with the share: when the user stops sharing or leaves.
type (
	SetScreenAnnotationOthersAllowed struct{ Allowed bool }
	UpsertScreenAnnotation           struct {
		Target  string
		Element spacestate.ScreenAnnotationElement
	}
	RemoveScreenAnnotation struct{ Target, ElementID string }
	ClearScreenAnnotations struct{}
)

// screenAnnotationMaxElements is SCREEN_ANNOTATION_MAX_ELEMENTS: past it, the oldest elements go.
const screenAnnotationMaxElements = 500

func (s *spaceState) setScreenAnnotationOthersAllowed(sender *SpaceUser, q SetScreenAnnotationOthersAllowed) error {
	return s.updateState(func(st *spacestate.SpaceState) error {
		a := annotationsOf(st, sender.ID)
		a.OthersAllowed = q.Allowed
		st.Annotations[sender.ID] = a
		return nil
	})
}

// upsertScreenAnnotation adds a finished element, or replaces one of the sender's own (same id). The author is the
// sender, whatever the client claims; the schema check of updateState refuses a malformed element.
func (s *spaceState) upsertScreenAnnotation(sender *SpaceUser, q UpsertScreenAnnotation) error {
	if t := s.members[q.Target]; t == nil || !t.user.ScreenSharingState {
		return fmt.Errorf("User %s is not sharing their screen", q.Target)
	}
	existing, ok := s.state.Annotations[q.Target]
	if sender.ID != q.Target && (!ok || !existing.OthersAllowed) {
		return errors.New("Annotations on this screen share are reserved to the user sharing it")
	}
	el := q.Element
	el.At = s.now()
	if previous, ok := existing.Elements[el.ID]; ok {
		if previous.AuthorUserID != sender.ID {
			return errors.New("Only the author of an annotation can change it")
		}
		el.At = previous.At
	}
	el.AuthorUserID = sender.ID
	return s.updateState(func(st *spacestate.SpaceState) error {
		a := annotationsOf(st, q.Target)
		a.Elements[el.ID] = el
		if extra := len(a.Elements) - screenAnnotationMaxElements; extra > 0 {
			ids := slices.SortedFunc(maps.Keys(a.Elements), func(x, y string) int { return a.Elements[x].At - a.Elements[y].At })
			for _, id := range ids[:extra] {
				delete(a.Elements, id)
			}
		}
		st.Annotations[q.Target] = a
		return nil
	})
}

// removeScreenAnnotation: each user erases their own elements; the user sharing the screen erases any of them.
func (s *spaceState) removeScreenAnnotation(sender *SpaceUser, q RemoveScreenAnnotation) error {
	el, ok := s.state.Annotations[q.Target].Elements[q.ElementID]
	if !ok {
		return nil
	}
	if sender.ID != q.Target && el.AuthorUserID != sender.ID {
		return errors.New("Only the author or the user sharing the screen can erase an annotation")
	}
	return s.updateState(func(st *spacestate.SpaceState) error {
		delete(st.Annotations[q.Target].Elements, q.ElementID)
		return nil
	})
}

// clearScreenAnnotations: the user sharing their screen erases everything drawn on it.
func (s *spaceState) clearScreenAnnotations(sender *SpaceUser) error {
	return s.updateState(func(st *spacestate.SpaceState) error {
		if a, ok := st.Annotations[sender.ID]; ok {
			a.Elements = map[string]spacestate.ScreenAnnotationElement{}
			st.Annotations[sender.ID] = a
		}
		return nil
	})
}

// forgetScreenAnnotations drops what was drawn on the share of id, which stopped or left.
func forgetScreenAnnotations(st *spacestate.SpaceState, id string) {
	delete(st.Annotations, id)
}

func annotationsOf(st *spacestate.SpaceState, id string) spacestate.ScreenAnnotation {
	if st.Annotations == nil {
		st.Annotations = map[string]spacestate.ScreenAnnotation{}
	}
	a, ok := st.Annotations[id]
	if !ok || a.Elements == nil {
		a.Elements = map[string]spacestate.ScreenAnnotationElement{}
	}
	return a
}
