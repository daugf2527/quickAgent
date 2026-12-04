import { describe, expect, it } from 'vitest';
import { addMark, editMark, History, initialPages, move, parseRanges, remove, removeMark, rotate, type Mark } from '../src/state';
const mark: Mark = { id: 'a', kind: 'highlight', from: [1, 2], to: [3, 4] };
describe('page and annotation state', () => {
  it('reorders original identities without mutating the prior order', () => {
    const before = initialPages(3);
    expect(move(before, 3, 0).map(page => page.source)).toEqual([3, 1, 2]);
    expect(before.map(page => page.source)).toEqual([1, 2, 3]);
  });
  it('rotates modulo 360 and refuses to delete the last page', () => {
    const pages = initialPages(2);
    expect(rotate(pages, 1, -90)[0].rotation).toBe(270);
    expect(rotate(pages, 1, 720)[0].rotation).toBe(0);
    const one = remove(pages, 1);
    expect(one.map(p => p.source)).toEqual([2]);
    expect(remove(one, 2)).toBe(one);
  });
  it('adds, edits and removes a mark independently of page order', () => {
    const before = initialPages(2);
    const added = move(addMark(before, 2, mark), 2, 0);
    const edited = editMark(added, 2, { ...mark, kind: 'box' });
    expect(added[0].marks[0].kind).toBe('highlight');
    expect(edited[0].marks[0].kind).toBe('box');
    expect(removeMark(edited, 2, 'a')[0].marks).toHaveLength(0);
    expect(before[1].marks).toHaveLength(0);
  });
  it('undoes, redoes and invalidates a redo branch after a new edit', () => {
    const original = initialPages(3);
    const history = new History(original);
    const rotated = rotate(original, 1);
    history.commit(rotated); history.commit(addMark(rotated, 1, mark));
    expect(history.undo()).toBe(rotated); expect(history.undo()).toBe(original);
    expect(history.redo()).toBe(rotated); expect(history.canRedo).toBe(true);
    history.commit(remove(rotated, 3)); expect(history.canRedo).toBe(false);
  });
  it('exposes only snapshots retained by the undo/redo window', () => {
    const history = new History('opened', 2);
    history.commit('merge 1'); history.commit('merge 2'); history.commit('merge 3');
    expect(history.values()).toEqual(['merge 1', 'merge 2', 'merge 3']);
    history.undo();
    history.commit('new branch');
    expect(history.values()).toEqual(['merge 1', 'merge 2', 'new branch']);
  });
  it('parses ordered ranges and rejects ambiguous or invalid inputs', () => {
    expect(parseRanges(' 4, 1 - 2 ', 5)).toEqual([4, 1, 2]);
    for (const ranges of ['', '0', '3-1', '2,1-3', '1-9', '1,', '1.5', '+1']) expect(() => parseRanges(ranges, 5)).toThrow();
  });
});

