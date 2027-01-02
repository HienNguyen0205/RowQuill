import { Plus, X } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { useMessage } from '../../app/strings';
import { errorMessage, type ObjectRef, type SchemaSnapshot } from '../../ipc/contracts';
import { relationKey } from './diagramLayout';
import { addQuerySource, emptySelect, suggestedJoins, type Aggregate, type Column, type Expression, type Operator, type Predicate, type QueryDraft, type SelectModel, type Source } from './queryDesign';
import { buildQueryDraft, queryDesign } from './schemaDesignClient';

const aggregates: Aggregate[] = ['count', 'sum', 'avg', 'min', 'max'];
const operators: Record<Operator, string> = { eq: '=', ne: '≠', lt: '<', le: '≤', gt: '>', ge: '≥', like: 'LIKE', isNull: 'IS NULL', isNotNull: 'IS NOT NULL' };
const requiresValue = (operator: Operator) => operator !== 'isNull' && operator !== 'isNotNull';
const encodeColumn = (column: Column | null) => column ? JSON.stringify(column) : '';
const update = <T,>(items: T[], index: number, replacement: T) => items.map((value, i) => i === index ? replacement : value);
const remove = <T,>(items: T[], index: number) => items.filter((_, i) => i !== index);

function ColumnPicker({ label, column, sources, snapshot, onChange, allowEmpty }: {
  label: string; column: Column | null; sources: Source[]; snapshot: SchemaSnapshot; onChange: (column: Column | null) => void; allowEmpty?: boolean;
}) {
  const t = useMessage();
  const options = sources.flatMap(source => {
    const shape = snapshot.relations.find(relation => relationKey(relation.object) === relationKey(source.object));
    return shape?.columns.map(field => ({ value: encodeColumn({ source: source.id, name: field.name }), label: `${source.alias || source.object.name}.${field.name}` })) ?? [];
  });
  const value = encodeColumn(column);
  return <label>{t(label)}<select value={value} onChange={event => onChange(event.target.value ? JSON.parse(event.target.value) as Column : null)}>
    <option value="" disabled={!allowEmpty}>{t(allowEmpty ? 'All rows (*)' : 'Choose a column')}</option>
    {value && !options.some(item => item.value === value) && <option value={value} disabled>{column?.name} · {t('Unavailable')}</option>}
    {options.map(option => <option key={option.value} value={option.value}>{option.label}</option>)}
  </select></label>;
}

function ExpressionPicker({ expression, sources, snapshot, allowAggregate, onChange }: {
  expression: Expression; sources: Source[]; snapshot: SchemaSnapshot; allowAggregate?: boolean; onChange: (value: Expression) => void;
}) {
  const t = useMessage();
  return <>
    {allowAggregate && <label>{t('Aggregate')}<select value={expression.aggregate ?? ''} onChange={event => onChange({ ...expression, aggregate: event.target.value as Aggregate || null })}>
      <option value="">{t('None')}</option>{aggregates.map(option => <option value={option} key={option}>{option.toUpperCase()}</option>)}
    </select></label>}
    <ColumnPicker label="Column" column={expression.column} sources={sources} snapshot={snapshot} allowEmpty={expression.aggregate === 'count'} onChange={column => onChange({ ...expression, column })} />
  </>;
}

export function QueryBuilder({ snapshot, seed, onDraft }: {
  snapshot: SchemaSnapshot; seed?: { object: ObjectRef; sequence: number }; onDraft: (draft: QueryDraft) => void;
}) {
  const t = useMessage();
  const [model, setModel] = useState<SelectModel>(emptySelect);
  const [values, setValues] = useState<Record<number, string>>({});
  const [sourceToAdd, setSourceToAdd] = useState('');
  const [preview, setPreview] = useState<QueryDraft>();
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const handledSeed = useRef(0);
  const generation = useRef(0);

  useEffect(() => {
    let current = true;
    setLoading(true);
    void queryDesign(snapshot.scope).then(saved => { if (current && saved) setModel(saved); })
      .catch(issue => { if (current) setError(errorMessage(issue)); })
      .finally(() => { if (current) setLoading(false); });
    return () => { current = false; generation.current++; };
  }, [snapshot.scope]);

  useEffect(() => {
    if (loading || busy || !seed || handledSeed.current === seed.sequence) return;
    handledSeed.current = seed.sequence;
    generation.current++;
    setPreview(undefined);
    setNotice('');
    setModel(current => addQuerySource(current, snapshot, seed.object));
  }, [busy, loading, seed, snapshot]);

  function change(next: SelectModel) {
    generation.current++;
    setModel(next); setPreview(undefined); setError(''); setNotice('');
  }

  function changeValues(next: Record<number, string>) {
    setValues(next);
    change(model);
  }

  function columnOf(sources = model.sources): Column | null {
    for (const source of sources) {
      const relation = snapshot.relations.find(relation => relationKey(relation.object) === relationKey(source.object));
      const first = relation?.columns[0];
      if (first) return { source: source.id, name: first.name };
    }
    return null;
  }

  const expression = (): Expression => ({ column: columnOf(), aggregate: null });

  function changeSource(index: number, source: Source) {
    change({ ...model, sources: update(model.sources, index, source) });
  }

  function removeSource(index: number) {
    const id = model.sources[index].id;
    const sources = remove(model.sources, index).map((source, i) => i === 0 ? { ...source, join: null } : {
      ...source, join: source.join && { ...source.join, pairs: source.join.pairs.filter(pair => pair.left.source !== id && pair.right.source !== id) },
    });
    const keep = (item: { expression: Expression }) => item.expression.column?.source !== id;
    const predicates = model.predicates.filter(keep);
    const having = model.having.filter(keep);
    setValues(Object.fromEntries([...predicates, ...having].filter(item => values[item.id] !== undefined).map(item => [item.id, values[item.id]])));
    change({ ...model, sources, projections: model.projections.filter(keep), predicates, having, orderBy: model.orderBy.filter(keep), groupBy: model.groupBy.filter(item => item.source !== id) });
  }

  function addPredicate(clause: 'predicates' | 'having') {
    let id = 1;
    while ([...model.predicates, ...model.having].some(condition => condition.id === id)) id++;
    change({ ...model, [clause]: [...model[clause], { id, expression: clause === 'having' ? { column: null, aggregate: 'count' } : expression(), operator: 'eq', valueKind: 'auto' }] });
  }

  async function submit(action: 'save' | 'preview' | 'open') {
    const request = ++generation.current;
    setBusy(true); setError(''); setNotice('');
    if (action !== 'save') setPreview(undefined);
    try {
      if (action === 'save') {
        await queryDesign(snapshot.scope, model);
        if (request === generation.current) setNotice(t('Query design saved.'));
        return;
      }
      const draft = await buildQueryDraft(snapshot.scope, model, values);
      if (request !== generation.current) return;
      setPreview(draft);
      if (action === 'open') {
        await queryDesign(snapshot.scope, model);
        if (request === generation.current) onDraft(draft);
      }
    } catch (issue) {
      if (request === generation.current) setError(errorMessage(issue));
    } finally {
      if (request === generation.current) setBusy(false);
    }
  }

  const removeButton = (label: string, onClick: () => void) => <button className="icon-button" type="button" aria-label={t(label)} onClick={onClick}><X size={15} /></button>;
  const addButton = (label: string, onClick: () => void, disabled = false) => <button className="quiet-button" type="button" disabled={disabled} onClick={onClick}><Plus size={14} />{t(label)}</button>;

  function predicatesEditor(clause: 'predicates' | 'having') {
    return <fieldset><legend>{clause === 'predicates' ? 'WHERE' : 'HAVING'}</legend>
      {model[clause].map((item, index) => {
        const replace = (next: Predicate) => change({ ...model, [clause]: update(model[clause], index, next) });
        return <div className="query-build-row" key={item.id}>
          <ExpressionPicker expression={item.expression} allowAggregate={clause === 'having'} sources={model.sources} snapshot={snapshot} onChange={expression => replace({ ...item, expression })} />
          <label>{t('Operator')}<select value={item.operator} onChange={event => {
            const operator = event.target.value as Operator;
            if (!requiresValue(operator)) setValues(({ [item.id]: _discard, ...rest }) => rest);
            replace({ ...item, operator });
          }}>{Object.entries(operators).map(([kind, label]) => <option value={kind} key={kind}>{label}</option>)}</select></label>
          {requiresValue(item.operator) && <><label>{t('Value type')}<select value={item.valueKind} onChange={event => replace({ ...item, valueKind: event.target.value as Predicate['valueKind'] })}>
            <option value="auto">{t('Auto')}</option><option value="text">{t('Text')}</option><option value="number">{t('Number')}</option>
          </select></label><label>{t('Parameter value')}<input value={values[item.id] ?? ''} placeholder={t('Enter later in the draft')} onChange={event => changeValues({ ...values, [item.id]: event.target.value })} /></label></>}
          {removeButton('Remove condition', () => {
            setValues(({ [item.id]: _discard, ...rest }) => rest);
            change({ ...model, [clause]: remove(model[clause], index) });
          })}
        </div>;
      })}
      {addButton('Add condition', () => addPredicate(clause), model.predicates.length + model.having.length >= 100)}
    </fieldset>;
  }

  return <section className="query-builder" aria-label={t('Visual query builder')}>
    {error && <p className="notice-error tool-status" role="alert">{t(error)}</p>}
    {notice && <p className="tool-status" role="status">{notice}</p>}
    {loading ? <p className="tool-status" role="status">{t('Loading query design…')}</p> : <fieldset className="query-build-editor" disabled={busy}>
      <fieldset><legend>{t('Sources')}</legend>
        <div className="query-build-row"><label>{t('Table or view')}<select value={sourceToAdd} onChange={event => setSourceToAdd(event.target.value)}>
          <option value="">{t('Choose a source')}</option>
          {snapshot.relations.map(relation => <option key={relationKey(relation.object)} value={relationKey(relation.object)}>{relation.object.name}</option>)}
        </select></label>{addButton('Add source', () => {
          const relation = snapshot.relations.find(item => relationKey(item.object) === sourceToAdd);
          if (relation) change(addQuerySource(model, snapshot, relation.object));
        }, !sourceToAdd || model.sources.length >= 12)}</div>
        {model.sources.length >= 12 && <p>{t('A query can have up to 12 sources.')}</p>}
        {model.sources.map((source, index) => {
          const earlier = model.sources.slice(0, index);
          const suggestions = source.join ? suggestedJoins(snapshot, earlier, source) : [];
          const join = source.join;
          const replacePairs = (pairs: NonNullable<typeof join>['pairs']) => { if (join) changeSource(index, { ...source, join: { ...join, pairs } }); };
          return <div className="query-source" key={source.id}>
            <div className="query-build-row"><strong>{source.object.name}</strong><label>{t('Source alias')}<input value={source.alias} onChange={event => changeSource(index, { ...source, alias: event.target.value })} /></label>
              {join && <label>{t('Join type')}<select value={join.kind} onChange={event => changeSource(index, { ...source, join: { ...join, kind: event.target.value as typeof join.kind } })}>
                <option value="inner">INNER JOIN</option><option value="left">LEFT JOIN</option>
              </select></label>}{removeButton('Remove source', () => removeSource(index))}</div>
            {suggestions.length > 0 && <div className="query-build-row"><label>{t('Foreign key join')}<select value="" onChange={event => { if (event.target.value) replacePairs(suggestions[Number(event.target.value) - 1].pairs); }}>
              <option value="">{t('Choose a foreign key')}</option>{suggestions.map((item, i) => <option key={i} value={i + 1}>{item.label}</option>)}
            </select></label></div>}
            {join?.pairs.map((pair, pairIndex) => <div className="query-build-row" key={pairIndex}>
              <ColumnPicker label="Earlier column" column={pair.left} sources={earlier} snapshot={snapshot} onChange={left => { if (left) replacePairs(update(join.pairs, pairIndex, { ...pair, left })); }} />
              <span aria-hidden="true">=</span><ColumnPicker label="Joined column" column={pair.right} sources={[source]} snapshot={snapshot} onChange={right => { if (right) replacePairs(update(join.pairs, pairIndex, { ...pair, right })); }} />
              {removeButton('Remove join condition', () => replacePairs(remove(join.pairs, pairIndex)))}
            </div>)}
            {join && addButton('Add join condition', () => {
              const left = columnOf(earlier), right = columnOf([source]);
              if (left && right) replacePairs([...join.pairs, { left, right }]);
            }, join.pairs.length >= 100 || !columnOf(earlier) || !columnOf([source]))}
          </div>;
        })}
      </fieldset>
      {model.sources.length > 0 && <>
        <fieldset><legend>{t('Output columns')}</legend>
          {model.projections.map((item, index) => <div className="query-build-row" key={index}>
            <ExpressionPicker expression={item.expression} allowAggregate sources={model.sources} snapshot={snapshot} onChange={expression => change({ ...model, projections: update(model.projections, index, { ...item, expression }) })} />
            <label>{t('Output alias')}<input value={item.alias ?? ''} onChange={event => change({ ...model, projections: update(model.projections, index, { ...item, alias: event.target.value || null }) })} /></label>
            {removeButton('Remove output column', () => change({ ...model, projections: remove(model.projections, index) }))}
          </div>)}
          {addButton('Add output column', () => change({ ...model, projections: [...model.projections, { expression: expression(), alias: null }] }), model.projections.length >= 100)}
        </fieldset>
        {predicatesEditor('predicates')}
        <fieldset><legend>GROUP BY</legend>
          {model.groupBy.map((item, index) => <div className="query-build-row" key={index}>
            <ColumnPicker label="Group column" column={item} sources={model.sources} snapshot={snapshot} onChange={column => { if (column) change({ ...model, groupBy: update(model.groupBy, index, column) }); }} />
            {removeButton('Remove group column', () => change({ ...model, groupBy: remove(model.groupBy, index) }))}
          </div>)}
          {addButton('Add group column', () => { const column = columnOf(); if (column) change({ ...model, groupBy: [...model.groupBy, column] }); }, !columnOf() || model.groupBy.length >= 100)}
        </fieldset>
        {predicatesEditor('having')}
        <fieldset><legend>ORDER BY</legend>
          {model.orderBy.map((item, index) => <div className="query-build-row" key={index}>
            <ExpressionPicker expression={item.expression} allowAggregate sources={model.sources} snapshot={snapshot} onChange={expression => change({ ...model, orderBy: update(model.orderBy, index, { ...item, expression }) })} />
            <label>{t('Direction')}<select value={item.descending ? 'desc' : 'asc'} onChange={event => change({ ...model, orderBy: update(model.orderBy, index, { ...item, descending: event.target.value === 'desc' }) })}>
              <option value="asc">ASC</option><option value="desc">DESC</option>
            </select></label>{removeButton('Remove sort column', () => change({ ...model, orderBy: remove(model.orderBy, index) }))}
          </div>)}
          {addButton('Add sort column', () => change({ ...model, orderBy: [...model.orderBy, { expression: expression(), descending: false }] }), model.orderBy.length >= 100)}
        </fieldset>
        <label className="query-build-limit">{t('Row limit')}<input type="number" min={1} max={10000} step={1} value={model.limit ?? ''} onChange={event => change({ ...model, limit: event.target.value === '' ? null : Math.trunc(event.target.valueAsNumber) })} /></label>
      </>}
    </fieldset>}
    <div className="query-build-actions">
      <button className="quiet-button" disabled={loading || busy} onClick={() => void submit('save')}>{t('Save query design')}</button>
      <button className="quiet-button" disabled={loading || busy || !model.sources.length} onClick={() => void submit('preview')}>{t('Preview SQL')}</button>
      <button className="primary-button" disabled={busy || !preview} onClick={() => void submit('open')}>{t('Open query draft')}</button>
    </div>
    {preview && <div className="query-build-preview">
      <pre tabIndex={0} aria-label={t('Generated SQL')}>{preview.sql}</pre>
      <div><h3>{t('Parameters')}</h3>{preview.parameters.length ? <ul>{preview.parameters.map(name => {
        const value = preview.bindings[name];
        return <li key={name}><code>:{name}</code> {value && value.kind !== 'null' ? value.value : t('Enter later in the draft')}</li>;
      })}</ul> : <p>{t('No parameters.')}</p>}</div>
    </div>}
  </section>;
}
