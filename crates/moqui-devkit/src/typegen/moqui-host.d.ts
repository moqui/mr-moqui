// The host surface of plans/ContextObjects.md (Server host methods) and the browser host of plans/QvtServerStatic.md.
// This part does not depend on the definitions. `moqui types` writes it beside the generated files.
// Declarations only: the QuickJS host does not read this file and does not enforce it.

// ---- host values ----

/**
 * A decimal on the server: a `rust_decimal` host value, not a JavaScript number. Operators are not overloaded, so
 * `amount + tax` and `amount * tax` are type errors here. `==` and `if (amount)` still compile; `moqui lint` flags them.
 * In the unwrapped projection, the locked-down template and the browser a decimal is a string.
 */
interface Decimal {
    add(other: Decimal | number | string): Decimal;
    subtract(other: Decimal | number | string): Decimal;
    multiply(other: Decimal | number | string): Decimal;
    /** Scale `max(left, right, 10)`. */
    divide(other: Decimal | number | string): Decimal;
    eq(other: Decimal | number | string): boolean;
    /** -1, 0 or 1. */
    compare(other: Decimal | number | string): number;
    isZero(): boolean;
    abs(): Decimal;
    negate(): Decimal;
    /** The digits after the decimal point. */
    scale(): number;
    /** Java's `divide(other, scale, roundingMode)`: the quotient rounded to `scale` places. The mode is a `RoundingMode` name or an old `ROUND_*` number. */
    divide(other: Decimal | number | string, scale: number, roundingMode?: string | number | null): Decimal;
    divideScaled(other: Decimal | number | string, scale: number, roundingMode?: string | number | null): Decimal;
    /** The plain text of the number, which `JSON.stringify` writes. */
    toJSON(): string;
    /** Java's `setScale`. Without a mode a value that needs rounding is an error. */
    setScale(scale: number, roundingMode?: string | number | null): Decimal;
    /** A JavaScript number, with float rounding. */
    toNumber(): number;
    toString(): string;
    /** Throws an error that names the method to use. */
    valueOf(): never;
}

/** A timestamp: text of epoch milliseconds on the server, branded so a plain string is not taken for one (docs/dev/JS-Globals.md). */
type Timestamp = string & { readonly __moquiTimestamp: never };

/** A value that converts to a decimal parameter: the host value, or text and numbers the validation converts. */
type DecimalInput = Decimal | number | string;
/** A value that converts to a timestamp parameter. */
type TimestampInput = Timestamp | string | number;

/** A plain map with no proven keys. */
type MoquiMap = Record<string, unknown>;

/**
 * The context stack as a map, Java's `ContextStack`; `ec.context` is the same object. A name no map holds reads as
 * null on the server. A name in the context wins over a method of the same name (`context.size` reads the name `size`
 * when one is set), so read such a name with `context.get("size")`.
 */
interface MoquiContext {
    [name: string]: unknown;
    get(name: string): unknown;
    getByString(name: string): unknown;
    /** Sets the name in the top map; returns the value it had. */
    put(name: string, value: unknown): unknown;
    putAll(map: MoquiMap | null): void;
    /** Removes the name from the top map; returns the value it had. */
    remove(name: string): unknown;
    containsKey(name: string): boolean;
    containsValue(value: unknown): boolean;
    keySet(): string[];
    values(): unknown[];
    entrySet(): { key: string; value: unknown; getKey(): string; getValue(): unknown }[];
    size(): number;
    isEmpty(): boolean;
    getCombinedMap(): MoquiMap;
    /** A new top map, empty or with the entries given. Returns the stack. */
    push(map?: MoquiMap | null): MoquiContext;
    /** Removes the top map and returns its entries. The last map cannot be popped. */
    pop(): MoquiMap;
    /** Sets the whole stack aside for an empty one, until `popContext()`. */
    pushContext(): MoquiContext;
    popContext(): MoquiContext;
    getRootMap(): MoquiMap;
    addRootMap(map: MoquiMap): void;
    /** Empties the top map. */
    clear(): void;
    /** One map for the execution context, shared by every service call in it. Values are copied in and out. */
    getSharedMap(): Record<string, unknown>;
    toString(): string;
}

// ---- entities ----

/** Filled by the generated `entities.d.ts`: one entry for each entity by full name, unique entity name, and short alias. */
interface MoquiEntityMap {}

/** What the generator knows of an entity: field types as the host's get returns them, primary key names, relationships. */
interface MoquiEntityShape {
    fields: object;
    pk: string;
    rel: object;
}

type MoquiEntityOf<N extends string> = N extends keyof MoquiEntityMap ? MoquiEntityMap[N] : never;
/** The field types of entity `N`, or a plain map when the entity is not loaded. */
type MoquiFields<N extends string> = [MoquiEntityOf<N>] extends [never]
    ? MoquiMap
    : MoquiEntityOf<N> extends MoquiEntityShape
      ? MoquiEntityOf<N>["fields"]
      : MoquiMap;
type MoquiFieldName<N extends string> = keyof MoquiFields<N> & string;
/** One key of a `type="json"` field, with the type it is compared as when that is not text: `customFields.weight:number-decimal`. */
type MoquiJsonKeyName<N extends string> = `${MoquiFieldName<N>}.${string}`;
type MoquiPk<N extends string> = [MoquiEntityOf<N>] extends [never]
    ? string
    : MoquiEntityOf<N> extends MoquiEntityShape
      ? MoquiEntityOf<N>["pk"] & string
      : string;
type MoquiRel<N extends string> = [MoquiEntityOf<N>] extends [never]
    ? Record<string, string>
    : MoquiEntityOf<N> extends MoquiEntityShape
      ? MoquiEntityOf<N>["rel"]
      : Record<string, string>;
type MoquiRelated<N extends string, R extends string> = R extends keyof MoquiRel<N>
    ? MoquiRel<N>[R] & string
    : string;

/** What a field set accepts: the entity layer converts text to the field type on write. */
type MoquiFieldInput<T> = T extends Decimal
    ? DecimalInput | null
    : T extends Timestamp
      ? TimestampInput | null
      : T extends number
        ? number | string | null
        : T extends boolean
          ? boolean | string | null
          : T | null;

/**
 * An entity value host object. Fields are read and written as properties (`value.statusId`, `value["statusId"]`) and
 * with `get` and `set`, as the QuickJS host exposes them. A method wins over a field of the same name. A relationship
 * name also reads as a property, the related value or list; use `findRelated`/`findRelatedOne` for a typed result.
 */
type EntityValue<N extends string = string> = EntityValueMethods<N> & MoquiFieldProperties<N>;
/** The fields of entity `N` as properties, except a name a method has. */
type MoquiFieldProperties<N extends string> = {
    [K in Exclude<MoquiFieldName<N>, keyof EntityValueMethods<N>>]: MoquiFields<N>[K] | null;
};
interface EntityValueMethods<N extends string = string> {
    get<K extends MoquiFieldName<N>>(field: K): MoquiFields<N>[K] | null;
    /** A key of a json field the find selected, named without its type. */
    get(field: MoquiJsonKeyName<N>): unknown;
    /** The setters and writes return the value, so they chain: `makeValue(name).setAll(fields).setSequencedIdPrimary().create()`. */
    set<K extends MoquiFieldName<N>>(field: K, value: MoquiFieldInput<MoquiFields<N>[K]>): this;
    setFields(fields: MoquiMap, setIfEmpty?: boolean, namePrefix?: string | null, pks?: boolean | null): this;
    /** `setFields(fields, true, null, null)`. */
    setAll(fields: MoquiMap | null): this;
    setString(field: string, value: string | null): this;
    setBytes(field: string, value: unknown): this;
    setSequencedIdPrimary(): this;
    setSequencedIdSecondary(): this;
    /** Whether the value holds the field, null or not. */
    isFieldSet(field: string): boolean;
    /** Whether the entity has a field of the name. */
    isField(field: string): boolean;
    /** Whether the code holding the value set the field, to what it held or not; in an entity ECA rule, whether the write's caller gave it. */
    isFieldGiven(field: string): boolean;
    /** Whether the field changed since the value was read or last written, so an update writes it. */
    isFieldModified(field: string): boolean;
    isModified(): boolean;
    /** Whether the field is encrypted and could not be decrypted, so it reads as a placeholder: not a value to compare with, sign with or send. */
    isUnreadable(field: string): boolean;
    /** What the field held when the value was read or last written. */
    getOriginalDbValue(field: string): unknown;
    /** Whether every primary key field has a value. */
    containsPrimaryKey(): boolean;
    /** The primary key values joined by `::`. */
    getPrimaryKeysString(): string;
    /** Whether each entry of the map equals the value's field. */
    mapMatches(fields: MoquiMap): boolean;
    /** By entity name, then the primary key fields, then the others: negative, zero or positive. */
    compareTo(other: EntityValue): number;
    isMutable(): boolean;
    getNoCheckSimple(field: string): unknown;
    /** The field converted, null for none. */
    getString(field: string): string | null;
    getBoolean(field: string): boolean | null;
    getLong(field: string): number | null;
    getDouble(field: string): number | null;
    getBigDecimal(field: string): Decimal | null;
    getTimestamp(field: string): Timestamp | null;
    getDate(field: string): unknown;
    getTime(field: string): unknown;
    getBytes(field: string): unknown;
    /** The value with the related records of a master definition (`default` when omitted), as plain objects. */
    getMasterValueMap(master?: string | null): MoquiMap;
    findRelatedCount(relationship: keyof MoquiRel<N> & string, byAndFields?: MoquiMap | null, useCache?: boolean | null): number;
    /** Reads the row of the primary key again and replaces the fields. False, and unchanged, when there is no row. */
    refresh(): boolean;
    /** Each field as an entry: `{key, value, getKey(), getValue()}`. */
    entrySet(): { key: string; value: unknown; getKey(): string; getValue(): unknown }[];
    /** The short entity name in words (`OrderPart` is `Order Part`). */
    getEntityNamePretty(): string;
    resolveEntityNamePretty(): string;
    /** The rows of every entity that holds a foreign key to this value, as one list. Skip by full name, short alias or entity name; an array or a Set. */
    findRelatedFk(skipEntities?: string[] | Set<string> | null): EntityList;
    getMap(): MoquiMap;
    /** Java's `getPlainValueMap`: the fields, the nulls removed, with `_entity` the short-or-full entity name, and the dependent relationships' values down `dependentLevels`. */
    getPlainValueMap(dependentLevels: number): MoquiMap;
    getEntityName(): string;
    resolveEntityName(): string;
    create(): this;
    createOrUpdate(): this;
    /** `createOrUpdate()`. */
    store(): this;
    /** A copy that shares nothing with this value. */
    cloneValue(): EntityValue<N>;
    /** The same entity with the same field values. */
    equals(other: unknown): boolean;
    update(): this;
    delete(): this;
    deleteRelated(relationship: keyof MoquiRel<N> & string): void;
    /** Deletes the rows of the named `many` relationships (names or short aliases), then this value. False, with nothing deleted, when rows of another entity still reference it. */
    deleteWithRelated(relationships?: string[] | Set<string> | null): boolean;
    findRelated<R extends keyof MoquiRel<N> & string>(
        relationship: R,
        byAndFields?: MoquiMap | null,
        orderBy?: string[] | null,
        useCache?: boolean | null,
        forUpdate?: boolean | null,
        /** MR Moqui: lock as `forUpdate` with Postgres's `FOR NO KEY UPDATE`; not with `forUpdate`. */
        forNoKeyUpdate?: boolean | null,
    ): EntityList<MoquiRelated<N, R>>;
    /** The primary key fields of the value. */
    getPrimaryKeys(): { [K in MoquiPk<N> & MoquiFieldName<N>]?: MoquiFields<N>[K] };
    findRelatedOne<R extends keyof MoquiRel<N> & string>(
        relationship: R,
        useCache?: boolean | null,
        forUpdate?: boolean | null,
        /** MR Moqui: lock as `forUpdate` with Postgres's `FOR NO KEY UPDATE`; not with `forUpdate`. */
        forNoKeyUpdate?: boolean | null,
    ): EntityValue<MoquiRelated<N, R>> | null;
}

/**
 * An entity list host object: index, length, iterable, the Array methods and Java's `EntityList` and `List` methods.
 * As in Java, the methods that filter or order (`filterByAnd`, `filterByDate`, `filterByCondition`, `filterByLimit`,
 * `orderByFields`, `removeByAnd`, `sort`, `reverse`) change the list and return it. The Array methods that give a new
 * array (`map`, `filter`, `slice`, `toSorted`) give an array of the rows and leave the list as it was.
 */
interface EntityList<N extends string = string> extends Iterable<EntityValue<N>> {
    readonly [index: number]: EntityValue<N>;
    readonly length: number;
    isEmpty(): boolean;
    first(): EntityValue<N> | null;
    getFirst(): EntityValue<N> | null;
    last(): EntityValue<N> | null;
    /** `filterByAnd(fields)` or `filterByAnd(name, value, name, value...)`: the list keeps the rows that match. */
    filterByAnd(fields: MoquiMap): this;
    filterByAnd(...namesAndValues: unknown[]): this;
    /** The list drops the rows that match. */
    removeByAnd(fields: MoquiMap): this;
    /** A new list of the rows that match. */
    findByAnd(fields: MoquiMap): EntityList<N>;
    findByAnd(...namesAndValues: unknown[]): EntityList<N>;
    /** The list keeps the rows the condition matches, or with `include` false those it does not. */
    filterByCondition(condition: EntityCondition, include?: boolean): this;
    /** `["name", "-other"]`: by each field in turn, `-` for descending. */
    orderByFields(fields: string[] | string | null): this;
    indexMatching(fields: MoquiMap): number;
    move(fromIndex: number, toIndex: number): this;
    add(value: EntityValue<N>): boolean;
    add(index: number, value: EntityValue<N>): boolean;
    addAll(values: Iterable<EntityValue<N>>): boolean;
    addIfMissing(value: EntityValue<N>): this;
    addAllIfMissing(values: Iterable<EntityValue<N>>): this;
    /** By index: the row removed, or null. By value: whether one was removed. */
    remove(index: number): EntityValue<N> | null;
    remove(value: EntityValue<N>): boolean;
    set(index: number, value: EntityValue<N>): EntityValue<N> | null;
    clear(): void;
    push(...values: EntityValue<N>[]): number;
    pop(): EntityValue<N> | undefined;
    shift(): EntityValue<N> | undefined;
    unshift(...values: EntityValue<N>[]): number;
    splice(start: number, deleteCount?: number, ...values: EntityValue<N>[]): EntityValue<N>[];
    reverse(): this;
    /** A new list of copies of the rows. */
    cloneList(): EntityList<N>;
    getValueMapList(): MoquiMap[];
    getPlainValueList(dependentLevels?: number): MoquiMap[];
    getMasterValueList(master?: string | null): MoquiMap[];
    find(callback: (value: EntityValue<N>, index: number) => unknown): EntityValue<N> | undefined;
    findIndex(callback: (value: EntityValue<N>, index: number) => unknown): number;
    some(callback: (value: EntityValue<N>, index: number) => unknown): boolean;
    every(callback: (value: EntityValue<N>, index: number) => unknown): boolean;
    reduce<T>(callback: (accumulator: T, value: EntityValue<N>, index: number) => T, initial: T): T;
    sort(compare?: (left: EntityValue<N>, right: EntityValue<N>) => number): this;
    includes(value: EntityValue<N>): boolean;
    indexOf(value: EntityValue<N>): number;
    slice(start?: number, end?: number): EntityValue<N>[];
    concat(...items: unknown[]): unknown[];
    join(separator?: string): string;
    forEach(callback: (value: EntityValue<N>, index: number) => void): void;
    get(index: number): EntityValue<N> | null;
    size(): number;
    getPartialList(offset: number, size: number, countLimit?: boolean): EntityList<N>;
    filterByDate(
        fromField?: string | null,
        thruField?: string | null,
        moment?: TimestampInput | null,
        ignoreIfEmpty?: boolean,
    ): this;
    /** The rows from `offset`, `limit` of them; or Java's form, by the `pageIndex` and `pageSize` of the context or of the map named in it. */
    filterByLimit(offset: number, limit: number): this;
    filterByLimit(inputFieldsMapName: string | null, alwaysPaginate: boolean): this;
    map<T>(callback: (value: EntityValue<N>, index: number) => T): T[];
    filter(callback: (value: EntityValue<N>, index: number) => boolean): EntityValue<N>[];
}

/**
 * A find's rows through a database cursor (`EntityFind.iterator()`), as Java's `EntityListIterator`. A move back or a
 * jump needs a scrolling find (`resultSetType(1004)`); a forward-only one throws.
 */
interface EntityListIterator<N extends string = string> extends Iterable<EntityValue<N>> {
    /** The next row; null after the last. */
    next(): EntityValue<N> | null;
    hasNext(): boolean;
    /** The row before; null before the first. */
    previous(): EntityValue<N> | null;
    hasPrevious(): boolean;
    nextIndex(): number;
    previousIndex(): number;
    /** Move to the first row; false when there is none. */
    first(): boolean;
    /** Move to the last row; false when there is none. */
    last(): boolean;
    beforeFirst(): void;
    afterLast(): void;
    /** Row `rowNum`, 1-based; from the end when negative. True when on a row. */
    absolute(rowNum: number): boolean;
    relative(rows: number): boolean;
    /** The current row, 1-based; 0 before the first. */
    currentIndex(): number;
    currentEntityValue(): EntityValue<N> | null;
    setFetchSize(rows: number): void;
    /** Every row: from the first when the find scrolls, else from here on. */
    getCompleteList(closeAfter?: boolean): EntityList<N>;
    /** Up to `limit` rows from row `offset`, 1-based from the first. */
    getPartialList(offset: number, limit: number, closeAfter?: boolean): EntityList<N>;
    /** Each row as its XML element, with dependents to `dependentLevels`; the records written. */
    writeXmlText(writer: { write(text: string): unknown }, prefix?: string | null, dependentLevels?: number): number;
    writeXmlTextMaster(writer: { write(text: string): unknown }, prefix?: string | null, masterName?: string): number;
    close(): void;
}

/** A condition made by `ec.entity.conditionFactory`. */
interface EntityCondition {
    readonly __moquiCondition: never;
    /** Compare text without regard to case. */
    ignoreCase(): EntityCondition;
    /** Whether a map or entity value of fields meets the condition. A SQL fragment cannot be checked. */
    mapMatches(fields: MoquiMap | EntityValue): boolean;
    /** Whether it meets any one comparison of the condition. */
    mapMatchesAny(fields: MoquiMap | EntityValue): boolean;
    /** Whether the condition names none of the map's keys. */
    mapKeysNotContained(fields: MoquiMap): boolean;
    /** The fields the condition requires to equal a value, put in the map given (or a new one). */
    populateMap(map?: MoquiMap | null): MoquiMap;
    toString(): string;
}

/** MR Moqui: what `ec.entity.vectorStatus` answers for a `type="vector"` field. */
interface MoquiVectorStatus {
    entityName: string;
    fieldName: string;
    available: boolean;
    /** Why the field is not available; empty when it is. */
    reason: string;
    profile: string;
    dimensions: number;
    frameworkFilled: boolean;
    /** Whether text can be embedded for it: a find by text, the fill job. */
    embedsText: boolean;
}

/** A find builder. Each chain method returns the builder; a run (`list()`, `one()`, `count()`) can be repeated. */
interface EntityFind<N extends string = string> {
    condition(field: MoquiFieldName<N> | MoquiJsonKeyName<N>, value: unknown): EntityFind<N>;
    /** The operator is a name of Java's factory: `equals`, `not-equals`, `less-than`, `greater`, `<=`, `like`, `in`, `between`, `is-null` and the rest. An unknown one is an error. */
    condition(field: MoquiFieldName<N> | MoquiJsonKeyName<N>, operator: string | null, value: unknown): EntityFind<N>;
    /** Rows in effect at the moment (now when empty): from is null or not after it, thru is null or after it. */
    conditionDate(fromField: string, thruField: string, moment?: TimestampInput | null): EntityFind<N>;
    condition(fields: MoquiMap | null): EntityFind<N>;
    condition(condition: EntityCondition | null): EntityFind<N>;
    havingCondition(condition: EntityCondition | MoquiMap | null): EntityFind<N>;
    searchFormMap(inputs: MoquiMap, defaultParameters?: MoquiMap | null, skipFields?: string | null, ...rest: unknown[]): EntityFind<N>;
    requireSearchFormParameters(require?: boolean): EntityFind<N>;
    useCache(flag?: boolean | null): EntityFind<N>;
    forUpdate(flag?: boolean | null): EntityFind<N>;
    /**
     * MR Moqui: `forUpdate` with Postgres's `FOR NO KEY UPDATE` (other databases lock for update). It does not block
     * another transaction's foreign key check on the rows, so an insert of a child row does not wait; for a lock whose
     * transaction changes no key field of the rows, such as an organization's Party serializing its postings.
     */
    forNoKeyUpdate(flag?: boolean | null): EntityFind<N>;
    useClone(flag?: boolean | null): EntityFind<N>;
    distinct(flag?: boolean | null): EntityFind<N>;
    disableAuthz(): EntityFind<N>;
    offset(offset: number | null): EntityFind<N>;
    /** The offset `pageIndex * pageSize`; Java's does not set the limit. */
    offset(pageIndex: number, pageSize: number): EntityFind<N>;
    /** Set the fields on each row found and update the ones that change. How many were updated. */
    updateAll(fieldsToSet: MoquiMap): number;
    limit(limit: number | null): EntityFind<N>;
    /** Comma separated fields, or a list of them. */
    selectField(field: string | string[]): EntityFind<N>;
    selectFields(fields: string[] | string): EntityFind<N>;
    getSelectFields(): string[];
    getEntityName(): string;
    /** Comma separated fields, or a list of them; `-` descending, `^` case-insensitive. */
    orderBy(fields: string | string[]): EntityFind<N>;
    /** The primary key as the order, after any given before; nothing for a view. */
    orderByKey(): EntityFind<N>;
    /** One field against another. */
    conditionToField(field: string, operator: string, toField: string): EntityFind<N>;
    /** `searchFormMap` over the context, or over the map named in it. */
    searchFormInputs(inputFieldsMapName: string | null, defaultOrderBy?: string | null, alwaysPaginate?: boolean): EntityFind<N>;
    searchFormInputs(inputFieldsMapName: string | null, defaultParameters: MoquiMap, defaultOrderBy?: string | null, alwaysPaginate?: boolean): EntityFind<N>;
    /** Each row with the related records of a master definition, as plain objects. */
    listMaster(master?: string | null): MoquiMap[];
    /** JDBC hints with no counterpart here; accepted so a chain that names them runs. */
    fetchSize(size: number | null): EntityFind<N>;
    maxRows(rows: number | null): EntityFind<N>;
    copy(): EntityFind<N>;
    one(): EntityValue<N> | null;
    /** A plain master graph retaining nested identities; `default` when omitted. */
    oneMaster(master?: string): MoquiMap | null;
    /**
     * MR Moqui: the rows nearest to a text or vector by a `type="vector"` field, nearest first, among the rows the
     * conditions leave. The find then has its own order and limit, and `list()` is its only run.
     */
    nearest(fieldName: string, options: string | number[] | { text?: string | null; vector?: number[] | null; limit?: number | null; minScore?: number | null }): EntityFind<N>;
    /** MR Moqui: the cosine similarity of each row of the last `list()` of a nearest find, in the rows' order. */
    nearestScores(): number[];
    list(): EntityList<N>;
    /**
     * Java's `EntityListIterator` over a database cursor, never held whole (`use-iterator` in XML actions): forward
     * only unless `resultSetType` is 1004 or 1005 (or the find is for update). Close it when done; it closes itself
     * after its last row.
     */
    iterator(): EntityListIterator<N>;
    /** 1003 `TYPE_FORWARD_ONLY` (the default), 1004 `TYPE_SCROLL_INSENSITIVE` or 1005 `TYPE_SCROLL_SENSITIVE`. */
    resultSetType(type: number): EntityFind<N>;
    getResultSetType(): number;
    /** Kept for Java code; an iterator here is read only. */
    resultSetConcurrency(concurrency: number): EntityFind<N>;
    count(): number;
    /** How many rows were deleted. */
    deleteAll(): number;
    /**
     * Delete the rows a chunk at a time by primary key, each chunk committed on its own; a failed chunk is logged and
     * passed over, and no chunk begins after `maxSeconds`. How many rows the committed chunks deleted.
     */
    purge(maxSeconds?: number, chunkSize?: number): number;
    getLimit(): number | null;
    getOffset(): number | null;
    /** `offset / pageSize`, 0 with no offset. */
    getPageIndex(): number;
    /** The limit, 20 with none. */
    getPageSize(): number;
}

// ---- services ----

interface MoquiParameterInfo {
    name: string;
    type: string;
    required: boolean;
    /** The parameter's own `parameter` element, as `getInParameter(name)` returns it. */
    parameterNode: { attribute(name: string): string | null };
}

/** Filled by the generated `services.d.ts`: input and output maps by service name. */
interface MoquiServiceIn {}
interface MoquiServiceOut {}

type MoquiAutoVerb = "create" | "store" | "update" | "delete";
type MoquiAutoInput<N extends string> = { [K in MoquiFieldName<N>]?: MoquiFieldInput<MoquiFields<N>[K]> } & {
    [R in keyof MoquiRel<N> & string]?: MoquiMap | MoquiMap[];
};
/**
 * The implicit entity-auto verbs. The validation of an implicit service declares no parameter; the runner needs the
 * primary key for `update` and `delete`, so those are required here. Nested related records go under a relationship name.
 */
type MoquiEntityAutoIn<V extends MoquiAutoVerb, N extends string> = V extends "update" | "delete"
    ? { [K in MoquiPk<N>]: MoquiFieldInput<MoquiFields<N>[K & MoquiFieldName<N>]> } & MoquiAutoInput<N>
    : MoquiAutoInput<N>;
/** What an entity-auto service returns: the primary key of the record. */
type MoquiEntityAutoOut<N extends string> = { [K in MoquiPk<N> & MoquiFieldName<N>]?: MoquiFields<N>[K] };

type MoquiAllEntityAutoIn = {
    [E in keyof MoquiEntityMap & string as `create#${E}`]: MoquiEntityAutoIn<"create", E>;
} & {
    [E in keyof MoquiEntityMap & string as `store#${E}`]: MoquiEntityAutoIn<"store", E>;
} & {
    [E in keyof MoquiEntityMap & string as `update#${E}`]: MoquiEntityAutoIn<"update", E>;
} & {
    [E in keyof MoquiEntityMap & string as `delete#${E}`]: MoquiEntityAutoIn<"delete", E>;
};

/** The input map of service `S`: a defined service, an implicit entity-auto verb, or a plain map for a name not loaded. */
type MoquiIn<S extends string> = S extends keyof MoquiServiceIn
    ? MoquiServiceIn[S]
    : S extends `${infer V}#${infer E}`
      ? V extends MoquiAutoVerb
          ? E extends keyof MoquiEntityMap
              ? MoquiEntityAutoIn<V, E>
              : MoquiMap
          : MoquiMap
      : S extends `${infer V}-${infer E}`
        ? V extends MoquiAutoVerb
            ? E extends keyof MoquiEntityMap
                ? MoquiEntityAutoIn<V, E>
                : MoquiMap
            : MoquiMap
        : MoquiMap;
type MoquiOut<S extends string> = S extends keyof MoquiServiceOut
    ? MoquiServiceOut[S]
    : S extends `${infer V}#${infer E}`
      ? V extends MoquiAutoVerb
          ? MoquiEntityAutoOut<E>
          : MoquiMap
      : MoquiMap;
/** Service names an editor completes. Any other string is accepted with a plain map. */
type MoquiServiceName = keyof MoquiServiceIn | keyof MoquiAllEntityAutoIn | (string & {});

interface ServiceCallOptions<Self> {
    disableAuthz(): Self;
    multi(flag?: boolean): Self;
    /** Protocol adapters may opt into typed exceptions instead of legacy error messages. */
    throwOnError(flag: boolean): Self;
    ignoreTransaction(flag?: boolean): Self;
    requireNewTransaction(flag?: boolean): Self;
    transactionTimeout(seconds: number | null): Self;
    useTransactionCache(flag?: boolean): Self;
    /** Input that fails validation is danger messages, not errors, and the call returns no results. */
    softValidate(flag?: boolean): Self;
    /** Java sends the call to another server of the cluster; here it is the same call. */
    distribute(flag?: boolean): Self;
    /** The call runs though the caller has error messages. */
    ignorePreviousError(flag?: boolean): Self;
    noRememberParameters(): Self;
    /** A generic tool's call of a service a request names: an entity-auto service of an entity no generic write takes is refused. */
    generic(flag?: boolean): Self;
    getServiceName(): string;
    /** The parameters set so far. */
    getCurrentParameters(): MoquiMap;
}

interface ServiceCallSync extends ServiceCallOptions<ServiceCallSync> {
    name<S extends MoquiServiceName & string>(name: S): ServiceCallSyncNamed<S>;
    /** Java's `name(verb, noun)` and `name(path, verb, noun)`; not typed by service. */
    name(verb: string, noun: string): ServiceCallSyncNamed<string>;
    name(path: string, verb: string, noun: string): ServiceCallSyncNamed<string>;
}

interface ServiceCallSyncNamed<S extends string> extends ServiceCallOptions<ServiceCallSyncNamed<S>> {
    parameters(parameters: MoquiIn<S>): ServiceCallSyncNamed<S>;
    parameter<K extends keyof MoquiIn<S> & string>(name: K, value: MoquiIn<S>[K]): ServiceCallSyncNamed<S>;
    /** An optional call: in a transaction of its own, its errors taken back; `call()` answers `{out, failure}`. */
    optional(flag?: boolean): ServiceCallOptional<S>;
    call(): MoquiOut<S>;
}

/** Why an optional call gave no results: `code` is a refusal's `CODE: ` prefix, `reason` text a page may show. */
interface ServiceCallFailure {
    kind: "refusal" | "unauthorized" | "authenticationRequired" | "fault" | "skipped";
    code: string | null;
    reason: string | null;
}

interface ServiceCallOptional<S extends string> extends ServiceCallOptions<ServiceCallOptional<S>> {
    parameters(parameters: MoquiIn<S>): ServiceCallOptional<S>;
    parameter<K extends keyof MoquiIn<S> & string>(name: K, value: MoquiIn<S>[K]): ServiceCallOptional<S>;
    /** The results when it worked (`failure` null), else `out` null and why. */
    call(): {out: MoquiOut<S> | null; failure: ServiceCallFailure | null};
}

interface ServiceCallAsync extends ServiceCallOptions<ServiceCallAsync> {
    name<S extends MoquiServiceName & string>(name: S): ServiceCallAsyncNamed<S>;
}

interface ServiceCallAsyncNamed<S extends string> extends ServiceCallOptions<ServiceCallAsyncNamed<S>> {
    parameters(parameters: MoquiIn<S>): ServiceCallAsyncNamed<S>;
    parameter<K extends keyof MoquiIn<S> & string>(name: K, value: MoquiIn<S>[K]): ServiceCallAsyncNamed<S>;
    call(): void;
    callFuture(): ServiceResultFuture<S>;
}

interface ServiceResultFuture<S extends string> {
    isDone(): boolean;
    get(timeoutMillis?: number): MoquiOut<S>;
}

/** A file or location a data load could not load, and why. */
interface DataLoadFailure {
    location: string;
    reason: string;
    /** With `restoreSnapshot`, how many records of one entity in the location the reason is about. */
    records?: number;
}

/** An entity a snapshot's load leaves out by rule: how many of its records, and why. */
interface DataLoadSkipped {
    entityName: string;
    records: number;
    reason: string;
}

/** `ec.entity.makeDataLoader()`: each setter returns the loader; `load`, `check`, `checkInfo` and `list` run it. */
interface EntityDataLoader {
    location(location: string): EntityDataLoader;
    locationList(locations: Iterable<string>): EntityDataLoader;
    xmlText(text: string): EntityDataLoader;
    csvText(text: string): EntityDataLoader;
    jsonText(text: string): EntityDataLoader;
    dataTypes(types: Iterable<string>): EntityDataLoader;
    componentNameList(names: Iterable<string>): EntityDataLoader;
    defaultValues(values: MoquiMap): EntityDataLoader;
    csvEntityName(name: string): EntityDataLoader;
    csvFieldNames(names: Iterable<string>): EntityDataLoader;
    csvDelimiter(delimiter: string): EntityDataLoader;
    csvCommentStart(commentStart: string): EntityDataLoader;
    csvQuoteChar(quoteChar: string): EntityDataLoader;
    /** The timeout of each of the load's transactions. */
    transactionTimeout(seconds: number): EntityDataLoader;
    useTryInsert(flag: boolean): EntityDataLoader;
    onlyCreate(flag: boolean): EntityDataLoader;
    dummyFks(flag: boolean): EntityDataLoader;
    disableEntityEca(flag: boolean): EntityDataLoader;
    disableAuditLog(flag: boolean): EntityDataLoader;
    disableFkCreate(flag: boolean): EntityDataLoader;
    disableDataFeed(flag: boolean): EntityDataLoader;
    messageNoActionFiles(flag: boolean): EntityDataLoader;
    restrictSensitiveEntities(flag: boolean): EntityDataLoader;
    protectUserAccounts(flag: boolean): EntityDataLoader;
    /** On an instance whose purpose is production: load demo data, whose accounts have published passwords, after all. */
    confirmDemoData(flag: boolean): EntityDataLoader;
    /** The warning that names those accounts, for a load that needs `confirmDemoData(true)`; null when nothing has to be confirmed. */
    demoDataWarning(): string | null;
    /** The import of a data snapshot: it goes on past what it cannot load, leaves out the entities a snapshot does not bring, and commits as it goes. */
    restoreSnapshot(flag: boolean): EntityDataLoader;
    /**
     * The records loaded. A file or location that failed is in the messages and, as `{location, reason}`, in failures; a text that fails throws.
     * With `restoreSnapshot` there is also a failure for each entity with records that did not load, and `skipped` has the entities left out by rule.
     */
    load(messages?: string[], failures?: DataLoadFailure[], skipped?: DataLoadSkipped[]): number;
    /** With no argument the messages of what did not match; with an array, the fields checked. */
    check(): string[];
    check(messages: string[]): number;
    /** With no argument the diff rows; with arrays, the fields checked. */
    checkInfo(): MoquiMap[];
    checkInfo(diffInfoList: MoquiMap[], messages?: string[]): number;
    /** The values of the records the data has, with nothing written; a location that failed is in the arrays given. */
    list(messages?: string[], failures?: DataLoadFailure[]): EntityList;
}

// ---- server ec: the facade surface ----

/** A custom field defined for an entity (docs/data/Custom-Fields.md), as `ec.entity.getCustomFields` answers it. */
interface MoquiCustomField {
    customFieldId: string;
    /** `customFields.weight`: its name in forms, finds and rows. */
    name: string;
    key: string;
    /** `weight:number-decimal`: the key as a write names it. */
    typedKey: string;
    label: string;
    help: string | null;
    /** An enumeration of CustomFieldType, such as `CftDecimal`. */
    type: string;
    required: boolean;
    defaultValue: string | null;
    minValue: string | null;
    maxValue: string | null;
    maxLength: number | null;
    showInList: boolean;
    isFilter: boolean;
    isIndexed: boolean;
    typeFieldName: string | null;
    recordTypes: string[];
    screens: string[];
    options: { value: string; label: string; ended: boolean }[];
    /** False only for one that `all` adds. */
    maySee: boolean;
    mayChange: boolean;
    ended: boolean;
    record: { entityName: string; text: string } | null;
}

interface MoquiEntityFacade {
    find<N extends (keyof MoquiEntityMap & string) | (string & {})>(entityName: N): EntityFind<N>;
    makeValue<N extends (keyof MoquiEntityMap & string) | (string & {})>(entityName: N): EntityValue<N>;
    /** Lock the periods of a group, phone number, presenter session or mail account and its user or permission before reading a grant for update. */
    lockGrantPeriods(entityName: string, ownerId: string, subjectId: string): void;
    makeDataLoader(): EntityDataLoader;
    getDataDocuments(...args: unknown[]): MoquiMap[];
    /** Flatten a graph to unpersisted values, inheriting keys and skipping read-only relationships. */
    getValueListFromPlainMap(graph: MoquiMap, entityName: string): EntityList;
    /** The `database-list` name of the database the entity's group is on (`postgres` for the embedded cluster). */
    getDatabaseConfName(entityName: string): string;
    /**
     * MR Moqui: the part of the page being made now shows this record, for Entity Watch: its tab is told when it changes.
     * With `focus` it is what the screen is about, so those who have it open see each other, unless `viewers` is false.
     * Call it only after the screen's own check that the user may see the record. `pk` is a map, or the one value of a one-key
     * entity. False when nothing is watched here.
     */
    watchRecord(entityName: string, pk: MoquiMap | string | number, options?: { focus?: boolean; viewers?: boolean } | null): boolean;
    /** MR Moqui: tell the tabs that show this record that it changed, after a write with SQL of your own. */
    noteChanged(entityName: string, pk: MoquiMap | string | number, fieldNames?: string[] | null): void;
    /** MR Moqui: the open tabs whose screen is about this record. Their users are not checked: decide who may see them. */
    getWatchers(entityName: string, pk: MoquiMap | string | number): { userId: string; tabId: string | null; visible: boolean; editing: boolean; read: boolean; mark: string | null }[];
    getLastChange(entityName: string, pk: MoquiMap | string | number): { userId: string; millisAgo: number } | null;
    /** MR Moqui: drop the watches of a session, of a user, or of one tab or part of a tab of a user. The tabs dropped. */
    clearWatches(options: { sessionId?: string; userId?: string; tabId?: string; scope?: string }): number;
    /** The next id of a sequence name, as text. No stagger is 0, no bank size 50. */
    sequencedIdPrimary(seqName: string, staggerMax?: number | null, bankSize?: number | null): string;
    /** Pin the next primary ids of an entity or sequence name to `nextSeqNum` through `nextSeqNum + bankSize`, factory wide. For tests. */
    tempSetSequencedIdPrimary(seqName: string, nextSeqNum: number, bankSize: number): void;
    /** The next id of the sequence comes from the database again. */
    tempResetSequencedIdPrimary(seqName: string): void;
    /** MR Moqui: whether a `type="vector"` field can be used now (Postgres with pgvector, a profile, its column), and why not. */
    vectorStatus(entityName: string, fieldName: string): MoquiVectorStatus;
    /** MR Moqui: the status of every `type="vector"` field of the entity model. */
    vectorFields(): MoquiVectorStatus[];
    /**
     * MR Moqui: set the vector of one row of a vector field that has no `embed-from`: numbers of the profile's length,
     * text to embed, or null to clear. `pk` is a map, or the one value of a one-key entity. True when the row was there.
     */
    setVector(entityName: string, pk: MoquiMap | string | number, fieldName: string, value: number[] | string | null): boolean;
    /** MR Moqui: one round of the vector fill job; with no field named, every framework-filled field that is available. */
    embedPendingVectors(options?: { entityName?: string | null; fieldName?: string | null; limit?: number | null } | null): MoquiMap[];
    /** MR Moqui: how many rows of the framework-filled vector fields wait for the fill job. */
    vectorBacklog(options?: { entityName?: string | null; fieldName?: string | null } | null): MoquiMap[];
    /**
     * MR Moqui: make the index that serves ranges and order of one key of a `type="json"` field
     * (`customFields.weight:number-decimal`), without blocking the table. True when the index is there; false when the
     * database did not make it, which is logged. Finds work without it. An error with a transaction open: call it from a
     * service with `transaction="ignore"` registered on commit.
     */
    addJsonKeyIndex(entityName: string, fieldName: string): boolean;
    /** MR Moqui: the custom fields defined for an entity that the user sees, in the order they are shown. */
    getCustomFields(entityName: string, all?: boolean): MoquiCustomField[];
    /** MR Moqui: the entities that have `customFields`, no views: what a custom field may be of. */
    getCustomFieldEntityNames(): string[];
    /**
     * MR Moqui: a condition for a find of EntityAuditLog that leaves out the changes of the custom fields the user does
     * not see; null when they see them all.
     */
    customFieldAuditCondition(entityName: string | string[]): EntityCondition | null;
    /** MR Moqui: drop the index `addJsonKeyIndex` made; true when it is gone. An error with a transaction open. */
    dropJsonKeyIndex(entityName: string, fieldName: string): boolean;
    /** The time zone of the database timestamps: UTC. Accepted and ignored as the fourth argument of `ec.l10n.format`. */
    readonly databaseTimeZone: string;
    /** By the primary key values in the entity's key order; null with fewer values than key fields. */
    fastFindOne<N extends (keyof MoquiEntityMap & string) | (string & {})>(entityName: N, useCache: boolean | null, disableAuthz: boolean | null, ...pkValues: unknown[]): EntityValue<N> | null;
    /** Each value created, in order. */
    createBulk(values: Iterable<EntityValue>): void;
    getEntityGroupName(entityName: string): string | null;
    /** Names for discovery. Existing callers see deprecated entities unless they opt out. */
    getAllEntityNames(filterRegexp?: string | null, excludeDeprecated?: boolean): string[];
    getAllEntitiesInfo(orderByField?: string | null, filterRegexp?: string | null, masterEntitiesOnly?: boolean,
        excludeViewEntities?: boolean): (MoquiMap & { fullEntityName: string; entityName: string; package: string;
        tableName: string; isView: string; encryptedFields: string[]; deprecated: boolean; rebuilt: boolean; runtime: boolean })[];
    getAllEntityRelatedFields(entityName: string, orderByField?: string | null, dbViewEntityName?: string | null):
        (MoquiMap & { entityName: string; fieldName: string; type: string; inDbView: boolean; deprecated: boolean })[];
    getEntityDefinition(entityName: string): (MoquiMap & {
        entityInfo: MoquiMap & { deprecated: boolean; rebuilt: boolean; runtime: boolean };
        /** The records that hold this one for the entity filters; null when a mark does not lead to one record. */
        filterParents: { entityName: string; through: "all" | "any"; empty: "nobody" | "shared" }[] | null;
        /** A view's members, each with its own fields that the view has a plain alias of; null for an entity. */
        memberEntities: { entityAlias: string; entityName: string; optional: boolean; aggregated: boolean;
            fieldNames: string[] }[] | null;
        getFieldInfo(fieldName: string): (MoquiMap & { name: string; type: string; isPk: boolean; deprecated: boolean }) | null;
    }) | null;
    getConditionFactory(): MoquiEntityFacade["conditionFactory"];
    readonly conditionFactory: {
        /** A condition joined to another: `makeCondition(left, "or", right)`. */
        makeCondition(left: EntityCondition, joinOperator: string, right: EntityCondition | MoquiMap | null): EntityCondition;
        makeConditionToField(field: string, operator: string, toField: string): EntityCondition;
        /** A condition every row meets. */
        getTrueCondition(): EntityCondition;
        /** The operator name of a `ComparisonOperator` enumeration id (`ENTCO_LESS` is `less`), or null. */
        comparisonOperatorFromEnumId(enumId: string): string | null;
        /** The fourth argument is Java's `orNull` (or the field is null); the fifth makes the comparison ignore case. `condition.ignoreCase()` does the same. */
        makeCondition(field: string, operator: string, value: unknown, orNull?: boolean, ignoreCase?: boolean): EntityCondition;
        /** A SQL fragment used as written, as in a view entity's aliases; null for empty text. */
        makeConditionWhere(sql: string): EntityCondition | null;
        /** A record of an entity (no view) names the row, by `on` (a field of the find to one of the record), and meets the condition, or the equalities of a map; with none any record does. The record is read without the entity filters. */
        makeConditionExists(entityName: string, on: MoquiMap, condition?: EntityCondition | MoquiMap | null): EntityCondition;
        /** A search by word: every word of `text` (the first 10) in one of the fields, ignoring case and taken as typed (`contains`); null when the text has no word. */
        makeContains(fields: string | string[], text: string | null): EntityCondition | null;
        /** A map or a record in the list is its entries compared with `mapOperator` (equals) and joined by `mapJoinOperator` (and); null is skipped, and anything else is an error. */
        makeCondition(conditions: (EntityCondition | MoquiMap | null | undefined)[], joinOperator?: string, mapOperator?: string, mapJoinOperator?: string): EntityCondition;
        /** The entries compared with `operator` (equals) and joined by `joinOperator` (and). */
        makeCondition(fields: MoquiMap, operator?: string, joinOperator?: string): EntityCondition;
        makeConditionDate(
            fromField: string | null,
            thruField: string | null,
            moment: TimestampInput | null,
            ignoreIfEmpty?: boolean,
            ignore?: string | boolean | null,
        ): EntityCondition | null;
        makeActionConditionDirect(
            field: string,
            operator: string | null,
            value: unknown,
            toField: string | null,
            ignoreCase: boolean | null,
            ignoreIfEmpty: boolean | null,
            orNull: boolean | null,
            not: boolean | null,
            ignore: string | boolean | null,
        ): EntityCondition | null;
    };
}

/** A finding of the theme adapter, with its package file and line (0 when not at a line). */
interface MoquiThemeDiagnostic {
    severity: "error" | "warning";
    code: string;
    file: string;
    line: number;
    message: string;
    section?: string;
    block?: string;
}

/** Lower the operator's theme budgets for one call; a higher value is ignored. */
interface MoquiThemeLimits {
    maxSections?: number;
    maxBlocks?: number;
    maxDepth?: number;
    maxIncludeDepth?: number;
    maxOutputBytes?: number;
    renderTimeMs?: number;
    pageTimeMs?: number;
    memoryBytes?: number;
}

/** A theme package: its text files by path; a binary asset's value is anything that is not text. */
interface MoquiThemePackage {
    files: Record<string, unknown>;
}

interface MoquiThemeAdapter {
    validate(
        pkg: MoquiThemePackage,
        options?: { requiredPageKinds?: string[]; apiVersion?: number; allowedOrigins?: string[]; limits?: MoquiThemeLimits } | null,
    ): { ok: boolean; engine: string; diagnostics: MoquiThemeDiagnostic[] };
    render(
        pkg: MoquiThemePackage,
        request: {
            template?: string;
            pageKind?: string;
            view: MoquiMap;
            components?: Record<string, { html?: string; error?: string; required?: boolean }>;
            references?: Record<string, MoquiMap>;
            media?: Record<string, MoquiMap>;
            sources?: Record<string, unknown>;
            assetUrls?: Record<string, string>;
            assetBase?: string;
            allowedOrigins?: string[];
            releaseId?: string;
            limits?: MoquiThemeLimits;
        },
    ): {
        ok: boolean;
        html: string;
        diagnostics: MoquiThemeDiagnostic[];
        omitted: { section: string; block?: string; reason: string }[];
        failedRequired: string[];
        dependencies: string[];
    };
    engines(): string[];
    /** Each engine with its renderer version (a new one may render a package differently) and view API versions. */
    engineInfo(): { id: string; rendererVersion: number; viewApiVersions: number[] }[];
    limits(): Required<MoquiThemeLimits>;
    sanitizeSvg(text: string): string;
    sanitizeRichText(html: string): string;
}

interface MoquiProtectedUse {
    recordEntityName: string;
    recordId: string;
    purpose: string;
    audience: string;
    retainUntilDate?: Timestamp | Date | null;
}

/** A resource reference, from `ec.resource.getLocationReference`; only some of its members are typed here, the rest
 * are in docs/dev/JS-Core-API.md (`ec.resource`). */
interface MoquiResourceReference {
    [member: string]: any;
    /** Whether it is there: true or false where that is known, thrown as an error where it cannot be told (a folder that
     * cannot be searched, an I/O error), where `exists` is false. */
    tryExists(): boolean;
}

interface MoquiResourceFacade {
    /** Localizes text shorter than 256 characters, then expands `${}` against the context and `map`. */
    expand(text: string, location?: string | null, map?: MoquiMap | null): string;
    expandNoL10n(text: string, location?: string | null, map?: MoquiMap | null): string;
    expression(expression: string, location?: string | null, map?: MoquiMap | null): unknown;
    condition(expression: string, location?: string | null, map?: MoquiMap | null): boolean;
    /**
     * The value of the script file (what it returns, or its last expression). With `method`, the function of that
     * name on the value is called and its result given. With `additionalContext`, its entries are in a context frame
     * of their own while the script runs.
     */
    script(location: string, method?: string | null, additionalContext?: MoquiMap | null): unknown;
    getContentType(filename: string): string | null;
    getLocationStream(location: string): unknown;
    /** A resource reference; its members are in docs/dev/JS-Core-API.md (`ec.resource`). */
    getLocationReference(location: string): MoquiResourceReference;
    getUriReference(uri: string): unknown;
    template(location: string, data?: MoquiMap | null): string;
    /** CommonMark as HTML, not sanitized; relative links resolved against `base` when given. */
    markdownHtml(text: string | null, base?: string | null): string;
    /** PDF bytes of an `html-print` (old name `xsl-fo`) document. `xslt` must be null and `out` is ignored. Throws when PDF is not available. */
    xslFoTransform(document: string, xslt?: null, out?: unknown, contentType?: string | null): Uint8Array;
    /** The Code 128 barcode of `text` as an inline `<svg>` sized in millimetres, for a print document. Lengths take CSS units
     * (or millimetres as a number); `height` includes the text under the bars. No text, or text outside ASCII, gives "". */
    code128Svg(
        text: unknown,
        options?: {
            height?: string | number;
            moduleWidth?: string | number;
            fontSize?: string | number;
            fontFamily?: string;
            humanReadable?: boolean;
            quietZone?: number | boolean;
        } | null,
    ): string;
    /** The theme composition adapter on the locked renderer (docs/ui/Themes.md): a theme package's files as data,
     * validated, and one page rendered with its view, within the budgets. */
    theme: MoquiThemeAdapter;
    /** A change set under one root (docs/data/Revision-Management.md, Change sets): one commit on git://, the changes in order elsewhere. */
    makeChangeSet(root: string): MoquiChangeSet;
    /** Write with a note for the version (the commit message on git://, versionNote on dbresource://). */
    putContent(location: string, content: unknown, note?: string | null): void;
    /** The last change of a file or directory; on git:// from the path index. Null when nothing is there. */
    getLastChange(location: string): MoquiResourceChange | null;
    getChildChanges(location: string): (MoquiResourceChange & { name: string })[];
    /** The versions under a location, newest first; on git:// each commit under the path with the paths it changed. */
    getChangeLog(location: string, limit?: number | null): { versionName: string; previousVersionName: string | null; versionDate: unknown; userId: string | null; note: string | null; paths: string[] }[];
    /** The bytes of every file under a location; more files than are counted (a million) throw. */
    getTreeSize(location: string): number;
    /** The same for a page that shows it: null when they were not counted in maxMillis, or are too many. */
    getTreeSize(location: string, maxMillis: number | null): number | null;
    /** How many files are under a location; more than are counted (a million) throw. */
    getTreeFileCount(location: string): number;
    /** What the storage names a file's content by (`location#versionName`: that version's), to pin a revision: the tag
     * and size to give sendPinnedResourceResponse. On disk:// its size and modification time. Null for a file:// one or
     * nothing there. */
    getContentAddress(location: string): { kind: "git-lfs" | "git-object" | "content-blob" | "digest" | "file-time"; id: string; size: number; tag: string } | null;
    /** What a page's address or an ETag has in place of a content's tag: for a disk:// file, or what was made of one, a name
     * by the server's key, as its tag says its size and time, the same on every server of an installation; else the tag. */
    getPublicTag(tag: string): string;
    /** A page of the files under a location (dbresource://, git://, disk://), a folder's files before its folders, by name in
     * the order of their UTF-8 bytes. `after` of a page asks for the next one, and only a null `after` is the end: a page may
     * be short or empty. `limit` is 500 and at most 5000. With `sinceVersion` on git:// (the `versionName` of an earlier
     * walk) only what changed since, deleted files marked; `wholeTreeNeeded` says to begin a walk without it. Links, names
     * that start with a dot, and what is in `problemList` are not in `fileList`, so take no such path for deleted. */
    walkChanges(location: string, options?: { after?: string | null; limit?: number | null; sinceVersion?: string | null } | null): {
        fileList: { path: string; size: number | null; date: number | null; versionName: string | null; tag: string | null; isDeleted: boolean }[];
        problemList: { path: string; isFolder: boolean; reason: string }[];
        after: string | null; versionName: string | null; isWholeTree: boolean; wholeTreeNeeded: boolean;
    };
    /** What a listing of a folder leaves out, at most `most` (100): on disk:// hidden names, links, special files and names
     * that are not UTF-8. Empty on other storage. */
    getUnlisted(location: string, most?: number | null): { name: string; reason: string }[];
    /** Whether the storage behind a location can be reached from this server, with the words for a user when not, and whether
     * the conf lets it be changed: a disk:// root this server lacks, or whose folder is not mounted, is not available, and
     * reading there throws. It says nothing of the location's own file. Other storage is always available. */
    getStorageStatus(location: string): { available: boolean; readOnly: boolean; message: string | null };
    /** The readOnly of getStorageStatus from the conf alone, without a look at the disk. */
    isStorageReadOnly(location: string): boolean;
    /** The folders of the server that disk:// locations are in (the conf's resource-facade/disk-root, not a drive's own directory), without their paths.
     * totalBytes and availableBytes are of the disk each is on, null where the folder is away or the platform does not say. */
    getDiskRoots(): { name: string; location: string; readOnly: boolean; available: boolean; totalBytes: number | null;
        availableBytes: number | null }[];
    /** Whether a disk:// location is that folder of the server, or in it, by where the two are on the disk: two roots of the
     * conf may be one folder, or a link to it. */
    isDiskWithin(location: string, folder: string): boolean;
    /** A version written back as the newest; the new version's name. */
    restoreVersion(location: string, versionName: string, note?: string | null): string | null;
    getVersionBytes(location: string, versionName: string): Uint8Array | null;
    contentTypeOf(filename: string): string | null;
    /** Whether a file of this name is one to edit as text: wider than isTextFilename (sql, py, toml, tsv, ics, ...). By the name only. */
    isEditableTextFilename(filename: string | null): boolean;
    /** A PNG thumbnail of an image, no side over maxSize (256); null when the bytes are not an image. */
    readonly imageAvailable: boolean;
    makeThumbnail(source: string, target: string, maxSize?: number | null): { width: number; height: number; contentType: string } | null;
    /** A chat sticker's picture: its type from its bytes, its sides from its header before it is decoded, a small decode. */
    makeStickerThumbnail(source: string, target: string, maxSide?: number | null, thumbSize?: number | null): { format?: string; contentType?: string; width?: number | null; height?: number | null; thumbWidth?: number; thumbHeight?: number; reasonCode?: "badType" | "tooLarge" };
    /** A page of a PDF, from 1 (the first when not given), as a PNG at target, no side over maxSize (1024), with the page count; a page it does not have writes nothing and is 0 by 0; null when there is no PDF engine or the PDF does not open. */
    makePdfPreview(source: string, target: string, maxSize?: number | null, page?: number | null): { width: number; height: number; pages: number; contentType: string } | null;
    /** The first rows of a sheet (the first when sheetName is empty), from the first used row and column; null when it is not a spreadsheet. */
    readSheetPreview(location: string, sheetName?: string | null, maxRows?: number | null, maxCols?: number | null): { sheetNames: string[]; sheetName: string; rows: unknown[][]; truncated: boolean } | null;
    /** One sheet of an xlsx, xlsb or ods as a CSV's rows of text, with each row's row in the sheet: each cell its saved value (a formula never calculated), a date ISO; an xls, or a sheet past a limit, is refused; null when it is not a spreadsheet. */
    readSheet(source: string | Uint8Array | { readAllBytes(): Uint8Array }, options?: { sheetName?: string | null; sheetIndex?: number | null; maxBytes?: number | null; maxRows?: number | null; maxColumns?: number | null; maxCellLength?: number | null; maxChars?: number | null } | null): { sheetNames: string[]; sheetName: string; rows: string[][]; rowNumbers: number[] } | null;
    /** Read-only SQL on a SQLite file (a location, bytes, an uploaded file or a stream) and its optional write-ahead log, in native code; a statement that writes is refused. */
    readSqlite(source: string | Uint8Array | { readAllBytes(): Uint8Array }, options?: { wal?: string | Uint8Array | { readAllBytes(): Uint8Array } | null; queries?: Record<string, string | { sql: string; params?: unknown[] }>; maxRows?: number | null; maxBytes?: number | null; maxResultBytes?: number | null; timeoutSeconds?: number | null } | null): { tables: { name: string; type: string; sql: string | null }[]; userVersion: number; results: Record<string, Record<string, unknown>[]> };
    /** The text of a PDF, spreadsheet or text file (maxChars, 100000), kept under runtime://tmp/file-text by cacheKey; "" when it has none; null with cacheOnly when not extracted yet; a spreadsheet not read for want of a slot throws and keeps nothing. */
    extractText(location: string, cacheKey: string, maxChars?: number | null, cacheOnly?: boolean | null): string | null;
    /** Unpack a zip, or a tar, gzipped or not (a location or a stream), under a location; past maxEntries (1000000) or maxBytes (4 GB) nothing is written. With entries, only those paths or file names, and none of them there is an error. */
    extractArchive(source: string | { readAllBytes(): Uint8Array }, target: string, limits?: { maxEntries?: number | null; maxBytes?: number | null; entries?: string[] | null } | null): { entries: { path: string; size: number }[]; folders: string[]; skipped: { path: string; reason: string }[] };
    /** A zip of the files at the entries' locations, each under its path, deflated or with stored true as it is; an entry that cannot be read is in failures. */
    writeZip(target: string, entries: { path: string; location: string; stored?: boolean | null }[]): { count: number; size: number; failures: { path: string; error: string }[] };
    /** The SHA-256 of the bytes, lower-case hex. */
    digestBytes(bytes: Uint8Array): string;
    /** Keep the exact bytes a business action relies on, as a use of that action; its id and SHA-256. */
    protectContent(bytes: Uint8Array, use: MoquiProtectedUse): { contentUseId: string; contentHash: string };
    /** The verified original bytes of this use; a missing, mismatched or unverified version throws. */
    readProtectedContent(contentUseId: string, use: MoquiProtectedUse): Uint8Array;
    /** The bytes observed for an imported use, verified or not, to show with its status; never for reuse. */
    readObservedContent(contentUseId: string, use: MoquiProtectedUse): Uint8Array;
    /** Release only this use after its retention date; shared bytes stay while another use holds them. */
    releaseProtectedContent(contentUseId: string, use: MoquiProtectedUse): void;
    /** The digest of text's UTF-8 bytes, lower-case hex (sha256 by default). */
    digestText(text: string | null, algorithm?: "sha256" | "sha1" | null): string;
    /** HMAC-SHA256 of message with key (both UTF-8), lower-case hex or unpadded base64url; throws without a key. */
    hmac(key: string, message: string | null, encoding?: "hex" | "base64url" | null): string;
    /** A signed grant for subject, valid ttlSeconds (3600); checkGrant verifies it with the same key. */
    makeGrant(key: string, subject: string, ttlSeconds?: number | null): string;
    /** Text in a new file of the server's user alone (0600, a random name under runtime/tmp/private); its runtime:// location. For text a job reads and deletes, never its parameters. */
    writePrivateFile(text: string | null, extension: string): string;
    checkGrant(key: string, subject: string, token: string | null): boolean;
}

interface MoquiChangeSet {
    /** isNew: on disk://, which keeps no versions, a file that is there already is not written over. */
    write(path: string, content: unknown, options?: { isNew?: boolean } | null): MoquiChangeSet;
    delete(path: string): MoquiChangeSet;
    move(from: string, to: string): MoquiChangeSet;
    mkdir(path: string): MoquiChangeSet;
    /** The versions written are by userId at date (a timestamp or milliseconds); the committer stays the current user. */
    author(userId: string | null, date?: unknown): MoquiChangeSet;
    size(): number;
    commit(message?: string | null): { versionName: string | null; applied: string[]; failures: { path: string; error: string }[] };
}

interface MoquiResourceChange {
    isFile: boolean;
    size: number | null;
    versionName: string | null;
    /** Milliseconds since the epoch. */
    date: number | null;
    userId: string | null;
    note: string | null;
}

interface MoquiL10nFacade {
    localize(text: string): string;
    format(value: unknown, pattern?: string | null): string;
    roundCurrency(amount: unknown, uomId?: string | null, precise?: boolean, roundingMode?: string | number | null): Decimal | null;
    formatCurrency(amount: unknown, uomId?: string | null, fractionDigits?: number | null, locale?: string | null, hideSymbol?: boolean): string;
    formatCurrencyNoSymbol(amount: unknown, uomId?: string | null, fractionDigits?: number | null): string;
    /** Text that names no offset is read in `timeZone`, else the user's. The locale is not used. */
    parseTimestamp(text: string, format?: string | null, locale?: string | null, timeZone?: string | null): Timestamp | null;
    /** `value` moved by `amount` of a time unit (`TF_day`, `TF_mon`, `day`, `month`, ...): exact below a day, on the calendar in
     * `timeZone` (else the user's) from a day up. A `yyyy-MM-dd` date comes back as date text; null gives null. */
    addPeriod(value: Timestamp | string | number | null, amount: number, uomId: string, timeZone?: string | null): Timestamp | string | null;
    parseDateTime(text: string, format?: string | null): Timestamp | null;
    parseDate(text: string, format?: string | null): unknown;
    parseTime(text: string, format?: string | null): unknown;
    parseNumber(text: string, format?: string | null): Decimal | null;
    formatNumber(value: unknown, pattern?: string | null): string;
    formatValue(value: unknown, pattern?: string | null): string;
}

/** The class of an error in the message facade (MD5-5): what a web answer with it is, 400, 500, 401 or 403. */
type MoquiErrorClass = "refusal" | "fault" | "authenticationRequired" | "unauthorized";

interface MoquiMessageFacade {
    /** A refusal: the request may not go; a web answer with only refusals is a 400. With an errorClass, one of it. */
    addError(message: string, errorClass?: MoquiErrorClass | null): void;
    /** A fault: the work failed (a caught exception, a remote that did not answer); a web answer with one is a 500. */
    addFault(message: string): void;
    addMessage(message: string, type?: string): void;
    addPublic(message: string, type?: string): void;
    hasError(): boolean;
    /** Whether an error now held is a fault (addFault, a service body that threw), not a refusal. */
    hasFault(): boolean;
    /** Whether a caught error is a fault: true unless it carries a refusal's moquiErrorKind or moquiRefusal: true. */
    isFault(error: unknown): boolean;
    /** The class of a caught error, or with none the class deciding the errors now held (null with none). */
    errorClass(error?: unknown): MoquiErrorClass | null;
    /** The marks for a thrown error of the class, or of the errors now held: {moquiRefusal} for any refusal, with
     * moquiErrorKind for a sign-in or an authorization refusal; {} a fault. */
    errorMark(errorClass?: MoquiErrorClass | null): {
        moquiRefusal?: true;
        moquiErrorKind?: "AuthenticationRequired" | "Unauthorized";
    };
    /** The status a web answer with the errors now held gets: 500, 401, 403 or 400; 200 with none. */
    errorStatus(): number;
    getErrorsString(): string;
    readonly errorsString: string;
    /** Clear active errors and validation errors, retaining informational messages. */
    clearErrors(): void;
    pushErrors(): void;
    popErrors(): void;
    /** Clear the errors, the messages and the public messages. */
    clearAll(): void;
    addValidationError(form: string | null, field: string | null, serviceName: string | null, message: string): void;
    /** A validation error a screen adds on purpose for a value of its request it could not read; only report errors let the screen keep its widgets. */
    addReportError(message: string, field?: string | null): void;
    /** The error texts, a validation error's message among them; empty when there are none. */
    readonly errors: string[];
    getErrors(): string[];
    readonly messages: string[];
    getMessages(): string[];
    /** Each message and a newline. */
    readonly messagesString: string;
    getMessagesString(): string;
    readonly messageInfos: MoquiMessageInfo[];
    getMessageInfos(): MoquiMessageInfo[];
    /** The messages added with `addPublic`, which a public site or portal may show. */
    readonly publicMessages: string[];
    getPublicMessages(): string[];
    readonly publicMessageInfos: MoquiMessageInfo[];
    getPublicMessageInfos(): MoquiMessageInfo[];
    readonly validationErrors: MoquiValidationError[];
    getValidationErrors(): MoquiValidationError[];
}

/** A message with its type: `info`, `success`, `warning` or `danger`. */
interface MoquiMessageInfo {
    message: string;
    typeString: string;
}

/** An error for one field of a form or service. `stringPretty` is Java's `toStringPretty()`. */
interface MoquiValidationError {
    form: string;
    field: string;
    serviceName: string;
    message: string;
    formPretty: string;
    fieldPretty: string;
    serviceNamePretty: string;
    stringPretty: string;
}

interface MoquiLoggerFacade {
    /** The level is a name or one of the level numbers below. */
    log(level: string | number, message: string, thrown?: unknown): void;
    trace(message: string, thrown?: unknown): void;
    debug(message: string, thrown?: unknown): void;
    info(message: string, thrown?: unknown): void;
    warn(message: string, thrown?: unknown): void;
    error(message: string, thrown?: unknown): void;
    /** Whether a message at the level would be written. */
    logEnabled(level: string | number): boolean;
    readonly OFF_INT: 0;
    readonly FATAL_INT: 100;
    readonly ERROR_INT: 200;
    readonly WARN_INT: 300;
    readonly INFO_INT: 400;
    readonly DEBUG_INT: 500;
    readonly TRACE_INT: 600;
    readonly ALL_INT: 2147483647;
}

interface MoquiUserFacade {
    readonly userId: string | null;
    getUserId(): string | null;
    readonly username: string | null;
    getUsername(): string | null;
    /** The currency of the signed-in user's account, or null. */
    readonly currencyUomId: string | null;
    getCurrencyUomId(): string | null;
    setCurrencyUomId(uomId: string | null): void;
    readonly visitorId: string | null;
    getVisitorId(): string | null;
    /** The user of the visit, which a later login in the same visit does not change. */
    getVisitUserId(): string | null;
    /** Whether the login key logged its user in; a key that does not adds an error message. With `scope` (`git`), a key made for that scope logs in too, and a key of another scope does not. */
    loginUserKey(loginKey: string, scope?: string): boolean;
    /** The old password of a password change, behind the login gate: password when it is the current password, resetPassword when it is a reset password still in date, signInCode when it is a sign-in code somebody made for the account (issue#SignInCode), typed with or without its spaces, until its end. A null or unknown userId, a locked or terminated account, an address outside ipAllowed and a wrong password are all null and take as long; a wrong one counts as a failed login. givenName is what the caller named the user by: guesses for a name with no account wait for each other as those of an account do. */
    checkOldPassword(userId: string | null, oldPassword: string | null, givenName?: string | null): "password" | "resetPassword" | "signInCode" | null;
    /** The user this web session may take the step for by what it proved in the last minutes, while the account's password is the same: signIn, the code that finishes a sign-in; passwordChange, the code that stands in for the old password; enrol, the first code of the factor that a recovery sets up (thirty minutes). */
    preAuthenticated(step: "signIn" | "passwordChange" | "enrol"): { userId: string; username: string; proof: "signIn" | "password" | "resetPassword" | "signInCode" | "factorRecovery" } | null;
    /** Keep in the session what checkOldPassword answered, for the code the password change asks for next. */
    keepPasswordProof(userId: string, proof: "password" | "resetPassword" | "signInCode"): void;
    /** A second factor's code that stands in for a login (validate#UserAuthcFactorCode with countFailure), behind the login gate: the id of the factor it verified, else null. A still disabled account is counted and its code not checked, no more of a user's codes are compared at once than the failures the account has left (one past them is counted and not compared), and a wrong code counts as a failed login. */
    checkCountedCode(userId: string | null, code: string | null): string | null;
    /** The code of a recovery of a lost second factor (moqui.security.FactorRecovery), behind the gate of checkCountedCode and counted as a failed login when wrong: the recovery's id, else null. siteId is the PASS site it is given at, empty for this server's own pages. It finishes no sign-in: openFactorEnrolment follows, and the code is good until the new factor is confirmed. */
    checkCountedRecoveryCode(userId: string | null, code: string | null, siteId?: string | null): string | null;
    /** The system user (uid) of the moqui operator command that runs this service, else null: a job, a queued call or a request has none, whoever wrote it. */
    operatorUid(): number | null;
    /** Once the code of a recovery was taken, turn the session's sign-in of that account, which waits for its second factor, into the setting up of a new one (preAuthenticated("enrol")). An error when no sign-in of it waits. */
    openFactorEnrolment(userId: string): void;
    /** Count a failed login of the account as a wrong password is counted: committed at once, and failures counted at once each counted; past the login rules' maxFailures the account locks. */
    countFailedLogin(userId: string): void;
    /** Whether the account of username may sign in now, read as the sign-in core reads it for a credential that is not the password (not disabled for good, not past its end date, not a display account, no password change owed; a lock window of the password does not stop it); changes nothing. For a protocol that checks its own credential. */
    accountMaySignIn(username: string): boolean;
    /** Whether the account of username is open now: not disabled for good, not past its end date (a lock window of the password does not stop it); changes nothing. For a device with its own credential (a SIP phone), which a pending password change, an expired password or a display account does not stop. */
    accountOpen(username: string): boolean;
    /** The username's canonical form (Unicode NFKC, trimmed, case folded): the form every sign-in finds the account by, and that no two accounts share (UserAccount.canonicalUsername). */
    canonicalUsername(username: string): string;
    /** Take a factor's code once: a single-use code (no step) only while it has not ended, an authenticator code only for a step after the last one taken. One conditional update in the caller's transaction, so of two right submissions of one code only one takes it; a caller that rolls back gives the code back. True when this call took it. */
    takeFactorCode(factorId: string, step?: number | string | null): boolean;
    /** The step an authenticator code of the secret is valid for now (one step either side) when it is after afterStep, the last step a code of the factor was taken for: a code works once. Null when the code is not valid now or its step was taken. */
    totpCodeStep(secret: string | null, code: string | null, afterStep: number | string | null): number | null;
    /** Whether this request comes from this machine (a loopback peer straight to the listener, no proxy's forwarding header), so the first administrator's form needs no setup secret. */
    readonly initialAdminLocal: boolean;
    /** Whether this request may create the first administrator: initialAdminLocal, or setupSecret is the one-time secret of the server's startup log. */
    initialAdminAllowed(setupSecret: string | null): boolean;
    /** With nobody logged in the session becomes anonymous; whether this call did that. */
    loginAnonymousIfNoUser(): boolean;
    /** A token for the subject that checkServerGrant accepts for the same purpose until ttlSeconds (3600; 1 second to 7 days) have passed, `<expiry millis>.<HMAC hex>`, keyed by a key the server derives for the purpose from its own secret, which no script reads. An error with no purpose, or when the server has no webapp-list/webapp[webroot]/session-config@cookie-key. */
    serverGrant(purpose: string, subject: string, ttlSeconds?: number | null): string;
    /** Whether the token is a serverGrant of this purpose and subject that has not expired; false for a null token. */
    checkServerGrant(purpose: string, subject: string, token: string | null): boolean;
    /** The range a period choice gives, in words: "Last 90 Days" for 30d at -3, "This Month", "2 Quarters Ago"; localized. */
    getPeriodLabel(period: string, poffset?: string | number | null): string;
    /** The label, the date it counts from and its dates: "Last 90 Days from 2026-10-17 (2026-07-19 to 2026-10-17)". */
    getPeriodDescription(period: string, poffset?: string | number | null, pdate?: string | null): string;
    /** The effective time as a Date. */
    getNowCalendar(): Date;
    readonly locale: string;
    getLocale(): string;
    readonly timeZone: string;
    getTimeZone(): string;
    /** The system's default locale, `instance@default-locale` as read at start: for a person who has chosen none and whose browser names none, and for work with no person. */
    readonly defaultLocale: string;
    /** The system's default time zone, `instance@default-time-zone` as read at start: for a person who has chosen none, and the server's own (a job's cron). */
    readonly defaultTimeZone: string;
    /** The signed-in `UserAccount` without its credential columns. */
    readonly userAccount: MoquiMap | null;
    /** The effective time when one is set, else now. */
    readonly nowTimestamp: Timestamp;
    /** `nowTimestamp`, date filters with no date, and the entity-auto `fromDate` and audit log stamps use this time for this execution context; null clears it. */
    setEffectiveTime(time: TimestampInput | null): void;
    readonly passwordRules: { minLength: number; minDigits: number; minOthers: number };
    /** Why the password may not become the account's, as the message to show, or null when it may: it is common or breached, contains a name of the account, the host or the organization (user-facade/password@screen), or a word of @refuse-words. The length and character minimums are passwordRules. For a new password only, never a sign-in. */
    passwordRefused(password: string | null, userId: string | null): string | null;
    /** Whether the user signs in with a second factor: they have one, or are in a group with requireAuthcFactor (signInFactors(userId).required). */
    secondFactorRequired(userId: string): boolean;
    /** What a sign-in asks for after the password: whether it asks, the factors whose code is taken, and, with none of those, whether the account has an email address a code can be sent to. */
    signInFactors(userId: string): { required: boolean; factorIds: string[]; accountEmail: boolean };
    /** The stored forms of a batch of printed single-use codes, in their order: argon2id, with one random salt for the batch. */
    printedCodeHashes(codes: string[]): string[];
    /** The index in storedHashes (single-use factors' factorOption) of the one the code is, or -1. One argon2 hash is made for each batch of printed codes among them. */
    matchSingleUseCode(code: string | null, storedHashes: (string | null)[]): number;
    /** The digest of what a sent code belongs to, which it keeps (UserAuthcFactor.attemptHash) and is taken in alone: the attempt of a session that proved a password and waits for the code, the session of a signed-in user, or the login key of a request signed in by one. */
    codeAttempt(): string;
    getPreference(key: string): string | null;
    /** The kind of login key this request's user signed in with (the `api_key` or `login_key` header, or `loginUserKey`): `device` (a device's key), `token` (an access token or a key for git alone, which only git over HTTP and the REST resources that declare `key-scope` git take), `session` (a `getLoginKey` key) or `scoped` (a key for one service, tasks or the gateway, which only that service's login and the REST resources that declare its `key-scope` take); null for any other login. A key made for one service signs in its request alone, never the web session. */
    readonly loginKeyKind: "device" | "token" | "session" | "scoped" | null;
    getLoginKeyKind(): "device" | "token" | "session" | "scoped" | null;
    /** The id of the `UserLoginKey` this request's user signed in with, with `loginKeyKind` (its stored hash, as the device list names a device; never the key itself); null for any other login. For this request only. */
    readonly loginKeyId: string | null;
    getLoginKeyId(): string | null;
    /** The agent this execution context works for: the `AgentDefinition` of the run (an MCP or A2A call, a drawer, chat or job run) whose tool called the service or rendered the screen, and the run's async work; null for a person's own request. */
    readonly agentId: string | null;
    getAgentId(): string | null;
    /** Whose agent's work this is: `agentId`, or `_NA_` where the session is narrowed by what the user turned off for agents and no agent is named; null for a person's own work, by an access token too. */
    readonly agentAtWork: string | null;
    getAgentAtWork(): string | null;
    /** The `moqui.server.Visit` id of this session, null outside one. */
    readonly visitId: string | null;
    getVisitId(): string | null;
    /** The `moqui.server.Visit` of this session as a map, null outside one. */
    readonly visit: MoquiMap | null;
    getVisit(): MoquiMap | null;
    /** What names this session in find#Sessions and what is kept for it alone: its visitId, or a key of its own where the server keeps no visits; null outside one. */
    readonly sessionKey: string | null;
    /** End another session of the signed-in user by its visit (`org.moqui.impl.UserServices.end#UserVisit`); the web sessions ended. */
    endVisit(visitId: string): number;
    /** A null or empty username or password fails as a wrong one does: false, with the message in ec.message. */
    loginUser(username: string | null, password: string | null): boolean;
    /** A job's login: leaves the account's hasLoggedOut as it is. secondFactorVerified: the caller verified this sign-in's second factor code, which finishes a strong sign-in. */
    internalLoginUser(username: string, secondFactorVerified?: boolean): boolean;
    /** Bounded delegation (SEC-ADM-05): why the current user may not act as or on the account `userId` (a privileged group they are not in, a sealed permission they lack, held by a current group of the account), or null when they may. */
    heldBeyond(userId: string): string | null;
    /** Whether the user's account, or that of the user given, is one from outside: it holds EXTERNAL_USER, or is in no group besides ALL_USERS. A failed read counts as outside; false without a user. */
    isOutsideAccount(userId?: string | null): boolean;
    /** Whether the session's user turned the permission off for agents (Assist settings) and this session is narrowed so: hasPermission is false for it then. False outside a narrowing and for a permission that restricts. */
    isPermissionWithheld(userPermissionId: string): boolean;
    /** The artifact groups the session's user turned off for agents (Assist settings), in id order, when this session is narrowed so; empty otherwise. Their allow and always-allow records do not count for the user, so code that reads ArtifactAuthz records itself leaves them out. */
    withheldArtifactGroupIds(): string[];
    /** Logs out and marks the account hasLoggedOut, which ends its sessions in every browser. */
    logoutUser(): boolean;
    /** Ends this context's login only, writing nothing to the account: the end of a job's internalLoginUser. */
    logoutLocal(): boolean;
}

/** An uploaded file. A script cannot hold the bytes. */
interface MoquiUploadedFile {
    readonly name: string;
    readonly fileName: string;
    readonly fieldName: string;
    readonly contentType: string;
    readonly size: number;
    /** The bytes as text in the charset (Java names: UTF-8, ISO-8859-1, windows-1252, UTF-16), UTF-8 by default. */
    getString(charset?: string): string;
    /** `dbresource://` only. */
    write(location: string): void;
    isInMemory(): boolean;
}

interface MoquiPageMessage {
    message: string;
    typeString: string;
}

interface MoquiWebFacade {
    /** The request's URL, path after the servlet path, its parts, body text and session; null (or empty) outside a request. */
    readonly requestUrl: string | null;
    readonly pathInfo: string | null;
    readonly pathInfoList: string[];
    readonly requestBodyText: string | null;
    readonly requestAttributes: MoquiMap;
    /** The validation errors of one field, of the submit that led here and of this request. */
    getFieldValidationErrors(fieldName: string): MoquiValidationError[];
    /** The bytes as the response. With no content type PDF, PNG, GIF and JPEG are told from the first bytes. */
    sendBytesResponse(bytes: Uint8Array | string | null, contentType?: string | null, inline?: boolean, filename?: string | null): void;
    readonly parameters: MoquiMap;
    readonly requestParameters: MoquiMap;
    readonly multiPartParameters: MoquiMap;
    readonly sessionAttributes: MoquiMap;
    readonly sessionToken: string;
    /** The first path segments the framework reserves on every host, as written (`Login`): the host's routes (`git`,
     * `ci`, `dav`, `mcp`...), its screens and sign-in, token and asset paths, and the segments it uses only in part
     * (`ci`, `.well-known`), then the first segment of each servlet the conf declares (`search`, a component's web
     * script such as `trk`). The names that own everything under them (a group, a mount, a handle) stay off all of
     * them (compare without case when its names are). There with no request too. */
    readonly reservedPaths: string[];
    /** The sub-paths the host uses of the partly reserved segments, `segment/sub-path` (`ci/runner`,
     * `.well-known/caldav`): a site page's route stays off these and the wholly reserved segments, and may take the
     * rest (`/.well-known/security.txt`, `/ci`). */
    readonly reservedSubPaths: string[];
    /** Whether this request's host serves the framework's screens (`/qapps`, `/Login`, the apps) beside its root's
     * own: false on a site of its own that refuses them (or leaves `framework-routes` unset), where a link to an app
     * goes to the webapp's own host (`getWebappRootUrl(true)`). True with no request. */
    readonly servesFrameworkScreens: boolean;
    /** Whether the status routes (`/status`, `/health`, `/metrics`) answer this request: one made on this machine with
     * no proxy in between, or by an address in the webroot's `status-ips`. False with no request. */
    readonly mayReadStatus: boolean;
    /** Rotate the browser session after authentication, preserving its server-side state. */
    rotateSession(): void;
    /** Start the browser session over, as a logout does: a new session id and token, no user, and none of the session's
     * attributes, messages or screen history. For a frontend whose sign-in is another server's (a remote PASS
     * deployment), when its visitor signs out. */
    renewSession(): void;
    /** Send this response no session: no session or visitor cookie and no session token. A request that came with no
     * session and nobody signed in keeps none and starts no Visit; one that has a session keeps it and is sent nothing
     * new (docs/security/Attack-Surface.md, Pages without a session). */
    declineSession(): void;
    /** This request tried a credential that was not valid (a wrong secret the script checks itself): the web protection
     * counts it toward the client address's auth-failure ban, as a wrong password. Nothing outside a request. */
    noteAuthFailure(): void;
    readonly savedMessages: string[];
    readonly savedErrors: string[];
    readonly savedValidationErrors: unknown[];
    readonly errorParameters: MoquiMap | null;
    sendJsonResponse(value: unknown): void;
    sendJsonError(status: number, message: string, error?: unknown): void;
    /** HTML, Java's single-quoted JSON, or plain text, from `Accept`. */
    sendError(errorCode: number, message?: string | null, throwable?: { message?: string } | null): void;
    /** text/plain by default; a file name sends the text as an attachment of that name. */
    sendTextResponse(text: string | null, contentType?: string | null, filename?: string | null): void;
    /** The bytes at a resource location, inline or (the default) as an attachment. 404 when nothing is there. */
    sendResourceResponse(location: string, inline?: boolean, fileName?: string | null, removeAfter?: boolean): void;
    /** One revision of a file (`location#versionName`, read by range where the storage can) when it is still the
     * content recorded by getContentAddress (its tag and size; else 409 and false), with that tag as its ETag (a
     * digest of a disk:// file's, which is its size and time); cached private, a GET's range and If-Range answered,
     * nothing written. */
    sendPinnedResourceResponse(location: string, checksum: string, size: number, inline?: boolean, filename?: string | null): boolean;
    saveScreenLastInfo(path?: string | null, parameters?: MoquiMap | null): void;
    getPageMessages(): MoquiPageMessage[];
    getScreenHistory(): { name: string; url: string; urlNoParams: string }[];
    getHostName(withPort?: boolean): string;
    getResourceDistinctValue(): string;
    /** Empty when a path-only link will do (in a request whose security matches useEncryption), else the scheme and
     * host: the render's base URL, or the conf webapp's host and port, never the request's Host header. */
    getWebappRootUrl(requireFullUrl?: boolean, useEncryption?: boolean | null): string;
    getWebappRootUrl(webappName: string, servletContextPath: string | null, requireFullUrl: boolean,
        useEncryption?: boolean | null): string;
    /** The servlet API's request of a web request, null with none (docs/interfaces/Web-Scripts.md). */
    readonly request: MoquiWebRequest | null;
    /** The servlet API's response of a web request, null with none. */
    readonly response: MoquiWebResponse | null;
    getRequest(): MoquiWebRequest | null;
    getResponse(): MoquiWebResponse | null;
}

/** A subset of `HttpServletRequest`; each field is also a getX() method, `secure` is isSecure(). */
interface MoquiWebRequest {
    readonly method: string;
    readonly requestURI: string;
    readonly queryString: string | null;
    readonly contextPath: string;
    readonly servletPath: string;
    readonly pathInfo: string | null;
    readonly scheme: string;
    readonly serverName: string;
    readonly serverPort: number;
    readonly secure: boolean;
    readonly remoteAddr: string;
    readonly contentType: string | null;
    readonly characterEncoding: string | null;
    readonly contentLength: number;
    /** The request headers as sent, names in lower case. */
    readonly headerPairs: [string, string][];
    getRequestURL(): string;
    getHeader(name: string): string | null;
    getHeaders(name: string): string[];
    getHeaderNames(): string[];
    getCookies(): { name: string; value: string }[];
    getParameter(name: string): string | null;
    getParameterValues(name: string): string[] | null;
    getParameterMap(): MoquiMap;
    getParameterNames(): string[];
    getAttribute(name: string): unknown;
    setAttribute(name: string, value: unknown): void;
    removeAttribute(name: string): void;
    getAttributeNames(): string[];
    getSession(): { id: string; getId(): string; getAttribute(name: string): unknown; setAttribute(name: string, value: unknown): void;
        removeAttribute(name: string): void; getAttributeNames(): string[] } | null;
    /** The raw body as text; empty for a multipart body. */
    bodyText(): string;
    bodyBytes(): Uint8Array;
}

/** A subset of `HttpServletResponse`. */
interface MoquiWebResponse {
    setStatus(status: number): void;
    getStatus(): number;
    setHeader(name: string, value: string | null): void;
    addHeader(name: string, value: string): void;
    getHeader(name: string): string | null;
    getHeaders(name: string): string[];
    getHeaderNames(): string[];
    containsHeader(name: string): boolean;
    setContentType(contentType: string): void;
    getContentType(): string | null;
    setCharacterEncoding(charset: string): void;
    write(content: string | Uint8Array): void;
    getWriter(): { write(text: string): void; print(text: string): void; println(text?: string): void; flush(): void };
    getOutputStream(): { write(bytes: Uint8Array | string): void; flush(): void };
    isCommitted(): boolean;
    sendError(status: number, message?: string | null): void;
    sendRedirect(location: string): void;
    /** The status, headers and body of an `ec.service.rest()` response as this response; a body `send()` left on the server
     * streams to the client without entering the script. */
    forward(upstream: unknown, options?: { skipHeaders?: string[] }): void;
}

/** The `config` of a web script handler: its conf element's name and init-params. */
interface MoquiWebHandlerConfig {
    readonly name: string;
    readonly location: string;
    readonly initParams: Record<string, string>;
    getInitParameter(name: string): string | null;
    getInitParameterNames(): string[];
}

interface MoquiScreenRenderOptions {
    screenPath: string;
    renderMode?: string;
    rootScreen?: string;
    baseLinkUrl?: string;
    lastStandalone?: string;
    parameters?: MoquiMap;
    /** A saved find to render with, whoever it is of: never an id that a request gives. */
    savedFind?: string;
    /** Under the read fence, every writing transition held: nothing the render runs may write or reach outside. */
    fenced?: boolean;
    /** A path whose target is a transition answers 404 and runs nothing. */
    screensOnly?: boolean;
}

interface MoquiScreenRenderBuilder {
    webappName(name: string): MoquiScreenRenderBuilder;
    rootScreen(location: string): MoquiScreenRenderBuilder;
    /** Ignored. */
    rootScreenFromHost(host: string): MoquiScreenRenderBuilder;
    screenPath(path: string): MoquiScreenRenderBuilder;
    renderMode(mode: string): MoquiScreenRenderBuilder;
    baseLinkUrl(url: string): MoquiScreenRenderBuilder;
    lastStandalone(value: string): MoquiScreenRenderBuilder;
    parameters(parameters: MoquiMap): MoquiScreenRenderBuilder;
    /** A saved find to render with, whoever it is of: never an id that a request gives. */
    savedFind(id: string): MoquiScreenRenderBuilder;
    render(): string;
    /** The document of a binary mode such as xlsx, or the UTF-8 of a text mode. */
    renderBytes(): Uint8Array;
}

/** One render of a `ScreenTest`. A failed render does not throw: its errors are in `errorMessages`. */
interface MoquiScreenTestRender {
    readonly screenPath: string;
    /** The response text, null when the render raised an error. */
    readonly output: string | null;
    readonly errorMessages: string[];
    readonly renderTime: number;
    readonly status: number | null;
    /** The output parsed as JSON, null when it is not JSON. */
    readonly jsonObject: unknown;
    assertContains(text: string): boolean;
    assertNotContains(text: string): boolean;
    assertNoErrors(): boolean;
    getOutput(): string | null;
    getErrorMessages(): string[];
    getRenderTime(): number;
}

interface MoquiScreenTest {
    rootScreen(location: string): MoquiScreenTest;
    /** Render paths are under this path of the root screen, such as `rest` or `apps/my`. */
    baseScreenPath(path: string): MoquiScreenTest;
    renderMode(mode: string): MoquiScreenTest;
    baseLinkUrl(url: string): MoquiScreenTest;
    /** Every render as an agent's screen session renders it (an agent's origin, fenced, writes held): what reaches a model. */
    agent(): MoquiScreenTest;
    /** Render as the current user; `requestMethod` is GET when not given. */
    render(screenPath: string, parameters?: MoquiMap | null, requestMethod?: string | null): MoquiScreenTestRender;
    renderAll(screenPaths: string[], parameters?: MoquiMap | null, requestMethod?: string | null): void;
    readonly renderCount: number;
    readonly errorCount: number;
    readonly renderTotalChars: number;
    /** Epoch millis when the test was made. */
    readonly startTime: number;
    getRenderCount(): number;
    getErrorCount(): number;
    getRenderTotalChars(): number;
    getStartTime(): number;
}

interface MoquiScreenFacade {
    /** Read metadata only; throws for missing or ambiguous mounts. */
    getTransitionInfo(root: string, location: string, name: string, method: string): {
        location: string; name: string; method: string; path: string; serviceName: string | null;
        pathParameters: string[]; parameterMap: Record<string, { name: string; required: boolean; hasDefault: boolean }>;
    };
    isRenderModeValid(mode: string): boolean;
    isRenderModeText(mode: string): boolean;
    /** A screen-output mode such as xlsx, whose render is bytes. */
    isRenderModeBinary(mode: string): boolean;
    /** `sri.isAgentRender()` for a script with no `sri`, such as a service a screen calls; false where no render is running. */
    isAgentRender(): boolean;
    getMimeTypeByMode(mode: string): string | null;
    /** The server-static qvt report of a screen with the full check (an html render with real data), as the current user. */
    staticReport(options: { rootScreen: string; screenPath: string; parameters?: Record<string, unknown> }): {
        location: string; path: string; verdict: "clean" | "static half only" | "violations" | "stays a server merge";
        marked: boolean; eligible: boolean; fullCheck: boolean; reasons: string[];
        violations: { kind: string; element: string; detail: string }[] };
    render(options: MoquiScreenRenderOptions): { status: number; contentType: string; text: string; bytes: Uint8Array };
    /** What a path of screen names reaches under the root screen (the webroot's when empty, ""), or null when it does not resolve. */
    pathTarget(rootScreen: string, path: string): "screen" | "transition" | "file" | null;
    /** The location of the screen a path of screen names names under the root screen (the webroot's when empty, ""; its last name's, not a default subscreen, through a no-sub-path wrapper), or null when it does not resolve (logged) or ends in a transition, a file or an extra path. May evaluate a conditional-default; runs no actions. */
    pathLocation(rootScreen: string, path: string): string | null;
    makeRender(): MoquiScreenRenderBuilder;
    /** Java's ScreenTest: renders whose errors are collected instead of thrown. */
    makeTest(): MoquiScreenTest;
    /** The host call under `makeTest().render()`. */
    testRender(options: MoquiScreenRenderOptions & { method?: string; baseScreenPath?: string }): { output: string | null; errorMessages: string[]; renderTime: number; status: number | null };
}

/** A tool a screen defines for agents, as `agentTools` of a spec lists it. */
interface MoquiAgentTool {
    name: string; title: string; description: string;
    authzAction: string;
    /** It only reads: it runs at once, in the read fence. */
    readOnly: boolean;
    /** The parameter with the id of the one document it changes. */
    document: string | null;
    hasPreview: boolean;
    /** A call of it can be undone (`take-back`). */
    hasTakeBack: boolean;
    /** The JSON schema of what a call gives, without the parameters the page has. */
    inputSchema: Record<string, unknown>;
}
/** In a spec (`moqui test`): what the screen at a path from the webroot, its query the page's parameters, offers agents. */
declare function agentTools(path: string): {
    location: string; title: string; skill: { text: string; skill: string | null } | null; tools: MoquiAgentTool[]; size: number };
/** In a spec: the answer of a screen's tool for agents run as the current user, or with `preview` what it would change;
 * with `inverse` {value, inverse, messages}, and with `takeBack` the call undone by that inverse. */
declare function agentTool(path: string, name: string, parameters?: MoquiMap | null, options?: { preview?: boolean; inverse?: boolean; takeBack?: unknown }): unknown;
/** In a spec: the entity filters that failed closed while `fn` ran, each entity and reason once. */
declare function closedFilters(fn: () => unknown): { entityName: string; message: string }[];

/** `ec.transaction`: the transaction of the default entity group, as Java's `TransactionFacade`. */
interface MoquiTransactionFacade {
    isTransactionInPlace(): boolean;
    isTransactionCacheActive(): boolean;
    /** Whether this call began a transaction: false when one is in place, which it joins. Timeout in seconds. */
    begin(timeout?: number | null): boolean;
    /** Commits when `began` is true or not given; nothing when it is false. */
    commit(began?: boolean): void;
    /** Rolls back when `began`, else marks the transaction in place rollback-only. */
    rollback(began: boolean, message?: string | null, error?: unknown): void;
    /** Rolls back the transaction in place. */
    rollback(message?: string | null, error?: unknown): void;
    setRollbackOnly(message?: string | null, error?: unknown): void;
    /** Whether a transaction was suspended. */
    suspend(): boolean;
    resume(): void;
    /** 0 active, 1 marked rollback-only, 6 no transaction. */
    getStatus(): number;
    readonly status: number;
    getStatusString(): string;
    readonly statusString: string;
    /** `body()` in the transaction in place, or in one of its own: committed when it returns, rolled back when it throws. */
    runUseOrBegin<T>(timeout: number | null, rollbackMessage: string | null, body: () => T): T;
    /** `body()` in a new transaction, the one in place suspended until it ends. */
    runRequireNew<T>(timeout: number | null, rollbackMessage: string | null, body: () => T): T;
    /** The same as `ec.entity.startTxCacheDb(readOnly)` and `ec.entity.stopTxCache()`. */
    initTransactionCache(readOnly?: boolean): void;
    flushAndDisableTransactionCache(): void;
}

interface MoquiServiceCallSpecial {
    name(name: string): MoquiServiceCallSpecial;
    name(verb: string, noun: string): MoquiServiceCallSpecial;
    name(path: string, verb: string, noun: string): MoquiServiceCallSpecial;
    parameters(map: MoquiMap): MoquiServiceCallSpecial;
    parameter(name: string, value: unknown): MoquiServiceCallSpecial;
    registerOnCommit(): void;
    registerOnRollback(): void;
    /** On this thread as soon as the transaction has committed; its messages go to `ec.message`, its errors to the log. */
    runOnCommit(): void;
}

/** `ec.service.rest()`, as Java's `RestClient`. */
interface MoquiRestClient {
    method(method: string): MoquiRestClient;
    getMethod(): string;
    uri(uri: string): MoquiRestClient;
    /** A builder: `uri().protocol("https").host(h).port(443).path(p).parameter(n, v).fragment(f).build()` gives the client. */
    uri(): MoquiRestUriBuilder;
    getUri(): string | null;
    getUriString(): string | null;
    addHeader(name: string, value: string): MoquiRestClient;
    addHeaders(headers: Record<string, string>): MoquiRestClient;
    /**
     * A header whose value is the setting `propertyName` (a conf selector such as `pass@client-secret`, or a property),
     * read by the host at send time and never given to the script; sent only to a URL under the base URL in the setting
     * `baseUrlPropertyName` (same scheme, host and port, a path at or below the base's), never on a redirect. Else the
     * call fails and nothing is sent.
     */
    addPropertyHeader(headerName: string, propertyName: string, baseUrlPropertyName: string): MoquiRestClient;
    /** Add a server setting as a percent-encoded query value under the configured base URL, without redirects. */
    addPropertyParameter(parameterName: string, propertyName: string, baseUrlPropertyName: string): MoquiRestClient;
    /** The Authorization header of HTTP basic authentication. */
    basicAuth(username: string, password: string): MoquiRestClient;
    contentType(contentType: string): MoquiRestClient;
    acceptContentType(contentType: string): MoquiRestClient;
    /** Named on the Content-Type of a text body; the text is sent as UTF-8. */
    encoding(characterEncoding: string): MoquiRestClient;
    text(body: string | null): MoquiRestClient;
    jsonObject(body: unknown): MoquiRestClient;
    addBodyParameter(name: string, value: unknown): MoquiRestClient;
    addBodyParameters(parameters: MoquiMap): MoquiRestClient;
    timeout(seconds: number): MoquiRestClient;
    bodyBytes(bytes: Uint8Array | null): MoquiRestClient;
    multipart(parts: unknown): MoquiRestClient;
    streamFrom(): MoquiRestClient;
    followRedirects(follow?: boolean): MoquiRestClient;
    /** Refuse a host that is or resolves to an internal address, redirects included; wins over `allowInternal()`. */
    denyInternal(): MoquiRestClient;
    /** On a production instance an internal address is refused unless this is called (false undoes it); a link-local one always is. */
    allowInternal(allow?: boolean): MoquiRestClient;
    call(): MoquiRestResponse;
    /** As `call()`, with the headers only as given and the body left on the server until it is read or forwarded. */
    send(): MoquiRestResponse;
    /** As `send()`, with a 2xx body written to a server file as it comes, never whole in script memory, whole or not at all: past options.maxBytes (4 GB) or with another MD5 than options.md5 it throws, and a file already there stays as it was. `timeout()` covers the whole download. An answer that is not a 2xx writes nothing and is the response, with at most 64 KiB of its text (downloaded false). */
    download(location: string, options?: { maxBytes?: number | null; md5?: string | null } | null): MoquiRestResponse;
    /** The call is made now, on this thread; the future holds its response. */
    callFuture(): { get(): MoquiRestResponse; isDone(): boolean };
}

interface MoquiRestUriBuilder {
    protocol(protocol: string): MoquiRestUriBuilder;
    host(host: string): MoquiRestUriBuilder;
    port(port: number): MoquiRestUriBuilder;
    path(path: string): MoquiRestUriBuilder;
    parameter(name: string, value: unknown): MoquiRestUriBuilder;
    parameters(parameters: MoquiMap): MoquiRestUriBuilder;
    fragment(fragment: string | null): MoquiRestUriBuilder;
    build(): MoquiRestClient;
}

interface MoquiRestResponse {
    readonly statusCode: number;
    getStatusCode(): number;
    getReasonPhrase(): string | null;
    /** Throws for a status outside 200 to 299; else the response. */
    checkError(): MoquiRestResponse;
    /** The body as text; with maxBytes, a body larger than that throws, and a kept body (send()) is not read past it. */
    text(maxBytes?: number): string | null;
    getBodyText(): string | null;
    /** The body as received; maxBytes as text's. */
    bytes(maxBytes?: number): Uint8Array | null;
    jsonObject(): unknown;
    /** The body parsed as XML. */
    xmlNode(): unknown;
    headerFirst(name: string): string | null;
    headerList(name: string): string[];
    /** The headers by lower case name, each with the list of its values. */
    headers(): Record<string, string[]>;
    getHeaders(): Record<string, string[]>;
    getContentType(): string | null;
    getUri(): string | null;
    /** `download()`: whether the body was written to a server file; false for any other response and for a non-2xx answer. */
    readonly downloaded: boolean;
    /** `download()`: the server file the 2xx body was written to. */
    readonly location: string | null;
    /** `download()`: the bytes written. */
    readonly size: number | null;
    /** `download()`: MD5 of the bytes written, lower-case hex; an integrity check of a published digest, not a signature. */
    readonly md5: string | null;
}

/** A named framework cache, from `ec.cache.getCache(name)`. Keys are text. */
interface MoquiCache {
    get(key: string): unknown;
    put(key: string, value: unknown): void;
    /** Whether the key was there. */
    remove(key: string): boolean;
    containsKey(key: string): boolean;
    clear(): void;
    getAndPut(key: string, value: unknown): unknown;
    getAndRemove(key: string): unknown;
    /** Whether the value was put. */
    putIfAbsent(key: string, value: unknown): boolean;
    /** Puts only when the key is there; whether it was. */
    replace(key: string, value: unknown): boolean;
    getAll(keys: string[]): MoquiMap;
    putAll(entries: MoquiMap): void;
    /** Those keys, or every entry with no argument. */
    removeAll(keys?: string[] | null): void;
    keySet(): string[];
    getName(): string;
    size(): number;
}

/** A frame of the artifact stack. */
interface MoquiArtifactFrame {
    name: string;
    typeEnumId: string;
    actionEnumId: string;
}

/** `ec.context`: the context stack, the same object as the name `context`. */
type MoquiEcContext = MoquiContext;

interface MoquiNotificationMessage {
    topic(topic: string): MoquiNotificationMessage;
    subTopic(subTopic: string): MoquiNotificationMessage;
    userId(userId: string): MoquiNotificationMessage;
    userIds(userIds: string[] | Set<string>): MoquiNotificationMessage;
    userGroupId(userGroupId: string): MoquiNotificationMessage;
    /** Only the named users and group receive it, never a subscriber to every message of the topic; no argument is true. */
    directOnly(flag?: boolean): MoquiNotificationMessage;
    message(message: MoquiMap | string): MoquiNotificationMessage;
    /** A template expanded with the message map when sent: `${...}` runs as script, so name message values, never concatenate them. */
    title(title: string): MoquiNotificationMessage;
    /** A URL taken as written, not expanded (the topic's linkTemplate is); of an array each recipient gets the first they may open. */
    link(link: string | string[]): MoquiNotificationMessage;
    type(type: "info" | "success" | "warning" | "danger"): MoquiNotificationMessage;
    showAlert(show?: boolean): MoquiNotificationMessage;
    alertNoAutoHide(flag?: boolean): MoquiNotificationMessage;
    persistOnSend(flag?: boolean): MoquiNotificationMessage;
    emailTemplateId(id: string): MoquiNotificationMessage;
    emailMessageSave(flag?: boolean): MoquiNotificationMessage;
    /** A `NotificationReason` enumeration id, or the short name of a seeded one (`mention`, `approval`, ...). */
    reason(reason: string): MoquiNotificationMessage;
    reasonEnumId(enumId: string): MoquiNotificationMessage;
    /** The record the notification is about. */
    record(entityName: string, recordId?: string): MoquiNotificationMessage;
    recordEntityName(entityName: string): MoquiNotificationMessage;
    recordId(recordId: string): MoquiNotificationMessage;
    /** Who did what the notification tells of; the current user when not set. */
    actorUserId(userId: string): MoquiNotificationMessage;
    /** The app root the notification comes from. */
    appName(name: string): MoquiNotificationMessage;
    send(persist?: boolean): MoquiNotificationMessage;
    getTopic(): string;
    /** The `NotificationTopic` value of the topic, or null. */
    getNotificationTopic(): EntityValue | null;
    /** Expanded by the last send, null before. */
    getTitle(): string | null;
    getLink(): string | null;
    getNotificationMessageId(): string | null;
    getNotifyUserIds(): string[];
}

/** The tools of the linked component crates that declare a type, by tool factory name. `tools.d.ts` adds to it. */
interface MoquiToolMap {}

/** A tool with no declared type: only the methods its Rust `Tool` exposes, taking and returning script values. */
interface MoquiTool {
    readonly [member: string]: (...args: unknown[]) => unknown;
}

/** `ec.factory.getToolFactory(name)`: a configured tool factory. */
interface MoquiToolFactory<T = MoquiTool> {
    readonly name: string;
    getInstance(...parameters: unknown[]): T;
}

/**
 * The server `ec` an action, a service script, or a script outside a render sees: the facade surface.
 * `ec.cache` and `ec.search` are outside the Server host methods list and are typed loosely.
 */
interface MoquiServerEc {
    /** The same as `ec.factory.getTool`. */
    getTool<K extends keyof MoquiToolMap>(name: K, ...parameters: unknown[]): MoquiToolMap[K];
    getTool(name: string, ...parameters: unknown[]): MoquiTool;
    readonly entity: MoquiEntityFacade;
    readonly service: {
        readonly ssoAvailable: boolean;
        /** A PASS frontend's client of its authority over the host's gRPC: `grpc://host:port`, `grpcs://host:port` or `edge:`. Throws in a build without gRPC. */
        passAuthority(endpoint: string): {
            call(call: MoquiMap): MoquiMap;
            upload(call: MoquiMap, file: unknown): MoquiMap;
            download(call: MoquiMap): MoquiMap;
            /** Whether the endpoint is `edge:` and an active pairing's setup names the site. */
            names(siteId: string): boolean;
        };
        /** Expanded declarations, including auto-parameters; does not execute the service. */
        getServiceDefinition(name: string): (MoquiMap & {
            /** The full name, `verb#noun` with its package path. */
            serviceName: string;
            verb: string;
            noun: string;
            inParameterNames: string[];
            inParameterInfoMap: Record<string, MoquiParameterInfo>;
            outParameterInfoMap: Record<string, MoquiParameterInfo>;
            getInParameter(name: string): { attribute(name: string): string | null } | null;
        }) | null;
        readonly restApi: {
            /** Resource path without `/rest/s1`; metadata only, not an authorization check. */
            resolveService(path: string, method: string): {
                serviceName: string; path: string; method: string; pathParameters: string[];
            };
        };
        lockInTransaction(scope: "CallLimit" | "LocationOwner", key: string): boolean;
        cleanupExpiredLocks(): void;
        claimShareZip(key: string): string | null;
        releaseShareZip(key: string, token: string): boolean;
        sync(): ServiceCallSync;
        async(): ServiceCallAsync;
        /** A service run when the transaction in place commits or rolls back. */
        special(): MoquiServiceCallSpecial;
        /** A `ServiceJob` by name: `ec.service.job(name).parameters({..}).run()` gives its job run id. */
        job(jobName: string): { parameters(map: MoquiMap): unknown; parameter(name: string, value: unknown): unknown; localOnly(flag?: boolean): unknown; withLock(flag?: boolean): unknown; run(): string };
        /** An HTTP client: `ec.service.rest().method("POST").uri(url).jsonObject(body).call()`. */
        rest(): MoquiRestClient;
        /** Epoch millis of the next time a Quartz cron expression (seconds first) is due after the moment, or null when never. */
        /** The next time the cron is due after `after` (now for null), read in `timeZone` (an IANA name), else the server's (`instance@default-time-zone`). */
        nextCronExecution(cron: string, after?: TimestampInput | null, timeZone?: string | null): number | null;
        /** English text; the locale and short format are not used. */
        getCronDescription(cron: string, locale?: unknown, shortFormat?: boolean): string;
        isLastRunBeforeLastSchedule(cron: string, lastRun?: TimestampInput | null, description?: string | null, now?: TimestampInput | null): boolean;
    };
    readonly resource: MoquiResourceFacade;
    readonly l10n: MoquiL10nFacade;
    readonly message: MoquiMessageFacade;
    readonly logger: MoquiLoggerFacade;
    readonly user: MoquiUserFacade;
    readonly web: MoquiWebFacade;
    readonly screen: MoquiScreenFacade;
    readonly context: MoquiEcContext;
    readonly factory: {
        readonly moquiVersion: string;
        getMoquiVersion(): string;
        /** Each component's location by its name, in load order. */
        getComponentBaseLocations(): Record<string, string>;
        isDestroyed(): boolean;
        /** The same objects as `ec.entity`, `ec.service` and the rest. */
        readonly entity: MoquiEntityFacade;
        readonly service: MoquiServerEc["service"];
        readonly l10n: MoquiL10nFacade;
        readonly resource: MoquiResourceFacade;
        readonly cache: MoquiServerEc["cache"];
        readonly screen: MoquiScreenFacade;
        readonly logger: MoquiLoggerFacade;
        /** Whether this binary has a build feature, as `moqui version` lists them (`git`, `imap`, `smtp`; `mail` is both of those). */
        hasFeature(name: string): boolean;
        /** Wait up to `retryLimit` (default 50) times 100 ms for async service work to finish; whether the pool is empty. */
        waitWorkerPoolEmpty(retryLimit?: number): boolean;
        /** Java's `getTool(name, parameters...)`: the object of a component's Rust tool factory. A tool that declares its type is in `MoquiToolMap` (`tools.d.ts`). */
        getTool<K extends keyof MoquiToolMap>(name: K, ...parameters: unknown[]): MoquiToolMap[K];
        getTool(name: string, ...parameters: unknown[]): MoquiTool;
        /** The running conf's attribute at a selector (`webapp-list/webapp[webroot]@transfer-workers`), or null when there is none or it is a secret. */
        getConfValue(selector: string): string | null;
        /** Whether the running conf's attribute at a selector, a secret one too, has a value other than empty or `CHANGEME`; the value is not returned. */
        isConfValueSet(selector: string): boolean;
        /** Write the decrypt log's held lines now, so a reader of `moqui.security.SecretAccessLog` sees the reads made until now. */
        flushSecretLog(): void;
        /** Whether the attribute at a selector holds a secret (a password, a key) by the conf schema or its name. */
        isConfSecret(selector: string): boolean;
        /** The tool factory a conf `tool-factory` element selected, or null when there is none of that name. */
        getToolFactory<K extends keyof MoquiToolMap>(name: K): MoquiToolFactory<MoquiToolMap[K]> | null;
        getToolFactory(name: string): MoquiToolFactory | null;
    };
    readonly cache: {
        getCache(name: string): MoquiCache;
        getLocalCache(name: string): MoquiCache;
        getDistributedCache(name: string): MoquiCache;
        cacheExists(name: string): boolean;
        getCacheNames(): string[];
        readonly cacheNames: string[];
        clearAllCaches(): void;
        clearCachesByPrefix(prefix: string): void;
    };
    /**
     * The tools calls (phase 11): cache admin, the entity and service model, screen statistics, the server status,
     * the SQL runner, the data writer and loader. They are outside the Server host methods list and typed loosely.
     */
    readonly artifactExecution: {
        isPermitted(name: string, artifactType?: string, action?: string): boolean;
        /**
         * The same question of the user's own authorization records: nothing is inherited from the frames on the stack. It is
         * asked with authorization required even where a caller disabled it, so a deny or no record is false there too; a call
         * with no user is allowed only by the records of every user (`ALL_USERS`).
         */
        isPermittedOwn(name: string, artifactType?: string, action?: string, artifactAuthzId?: string): boolean;
        /** Entity ECA rules do not run for this execution context's writes. Returns whether they were already disabled. */
        disableEntityEca(): boolean;
        enableEntityEca(): void;
        entityEcaDisabled(): boolean;
        /** The artifact names on the stack, top first, joined with ", ". */
        getStackNameString(): string;
        /** Authorization is not checked for this execution context until `enableAuthz()`. Returns whether it was already disabled. */
        disableAuthz(): boolean;
        enableAuthz(): void;
        /** Whether authorization is disabled now, by a script or by the caller (a call with `disableAuthz()`, a job); changes nothing. */
        authzDisabled(): boolean;
        /** Whether `disableAuthz()` (and a find's or a service call's) is refused here: a preview's proposed screen text runs. */
        authzLocked(): boolean;
        /**
         * `body()` with no user and authorization off, in a fresh execution context sharing the transaction; the caller's
         * user and authorization come back after. Only a service's own code may call it (docs/security/Attack-Surface.md).
         */
        runAsSystem<T>(body: () => T): T;
        /**
         * `body()` logged in as the user, in a fresh execution context sharing the transaction, with authorization on and
         * nothing inherited from the caller's artifacts. Throws when the user cannot log in. Only a service's own code may
         * call it.
         */
        runAsLogin<T>(username: string, body: () => T): T;
        /** No hit of this execution context is counted against a tarpit until `enableTarpit()`. Returns whether it was already disabled. */
        disableTarpit(): boolean;
        enableTarpit(): void;
        /** The frames of the artifact stack, top first. No history is kept: what ran is in the telemetry traces. */
        getStack(): MoquiArtifactFrame[];
        readonly stack: MoquiArtifactFrame[];
        getStackArray(): MoquiArtifactFrame[];
        peek(): MoquiArtifactFrame | null;
        /** A frame checked as any is; throws when the user is not authorized. The caller pops it. */
        push(name: string, typeEnumId?: string | null, actionEnumId?: string | null, requiresAuthz?: boolean): void;
        pop(): void;
        /** What runs under the top frame is authorized for an anonymous user, for every action or for view. */
        setAnonymousAuthorizedAll(): void;
        setAnonymousAuthorizedView(): void;
    };
    /** The root map of the context stack. */
    readonly contextRoot: MoquiMap;
    getContextRoot(): MoquiMap;
    /** Each member by its Java getter: `ec.getUser()` is `ec.user`. */
    getContext(): MoquiEcContext;
    getEntity(): MoquiEntityFacade;
    getResource(): MoquiResourceFacade;
    getL10n(): MoquiL10nFacade;
    getMessage(): MoquiMessageFacade;
    getLogger(): MoquiLoggerFacade;
    getUser(): MoquiUserFacade;
    getWeb(): MoquiWebFacade;
    getScreen(): MoquiScreenFacade;
    getService(): MoquiServerEc["service"];
    getFactory(): MoquiServerEc["factory"];
    getCache(): MoquiServerEc["cache"];
    getArtifactExecution(): MoquiServerEc["artifactExecution"];
    /** The signed-in user's notification messages, of one topic or all, as plain objects. */
    getNotificationMessages(topic?: string | null): MoquiMap[];
    readonly transaction: MoquiTransactionFacade;
    getTransaction(): MoquiTransactionFacade;
    /** A notification builder: `ec.makeNotificationMessage().topic("T").message({..}).userIds([..]).send()`. */
    makeNotificationMessage(): MoquiNotificationMessage;
    readonly search: { [method: string]: (...args: unknown[]) => unknown };
    /** The model calls of app code, in a build with the `llm` feature. */
    readonly llm: MoquiLlmFacade;
    /** A vault value, only from the lease the code runs under (plans/archive/Vault-Instances.md §3.7). */
    readonly vault: MoquiVaultFacade;
    /** The verdict of a message's Authentication-Results on its From. */
    readonly mail: MoquiMailFacade;
}

/**
 * `ec.mail`: the one reader of a received message's Authentication-Results (RFC 8601), quoted strings and comments
 * read as the RFC has them.
 */
interface MoquiMailFacade {
    /**
     * `"pass"`, `"fail"` or null for the From address `from`. `headers` is the raw header block, or the
     * Authentication-Results values topmost first; `trusted` an authserv-id or a list. `"fail"` when any field's first
     * DMARC result is fail for the From domain (its header.from that domain, or none named); `"pass"` only from the topmost field, of a trusted authserv-id, whose first DMARC result
     * passed for the From domain or whose first DKIM result passed for that very domain (strict alignment).
     */
    authVerdict(headers: string | string[] | null, from: string | null, trusted?: string | string[] | null): "pass" | "fail" | null;
}

/**
 * `ec.vault`: an operational vault item's value from the lease the code runs under, by its binding. Each read is an
 * event written before the value comes back; with no lease, a lease that names no such item, or one that has ended,
 * it throws. There is no member that hands out a vault value at will, and a leased value never goes into a queued or
 * scheduled call, a log or an event field (the stored-call paths refuse it).
 */
interface MoquiVaultFacade {
    /** The item's fields, by name. */
    leased(binding: string): { [field: string]: string };
    /** One field of the item. */
    leased(binding: string, field: string): string;
}

/**
 * `ec.llm`: one completion from a configured model (`model`, else the binding of `feature`, else a model of `tier`; or
 * `alias`, a name of the gateway's for a model or a feature, with neither beside it).
 * A model call is refused while a transaction is open unless its options give `allowInTransaction` (true or `"Y"`),
 * which suspends the transaction for the call and cuts the call to the time it has left.
 */
interface MoquiLlmFacade {
    /** With `schema` (a JSON schema) the reply is parsed and checked into `json`; a call that ends without an answer throws. */
    complete(options: {
        prompt?: string; system?: string; messages?: { role: "user" | "assistant"; text: string }[];
        alias?: string; model?: string; feature?: string; tier?: "fast" | "balanced" | "thorough";
        schema?: MoquiMap | string; schemaName?: string;
        reasoning?: "none" | "low" | "medium" | "high" | "max"; maxOutput?: number; timeoutSeconds?: number;
        allowInTransaction?: boolean | "Y";
        /** Only an endpoint marked local takes the call. */
        localOnly?: boolean;
        /** false: the content log keeps no text of the call. */
        logContent?: boolean;
    }): {
        text: string; json: unknown; modelId: string; finish: string; inputTokens: number;
        cachedInputTokens: number; outputTokens: number; cost: number | null; callIds: string[];
    };
    /**
     * `complete` with `onText(textSoFar)` called each time the model sends more text; a retry starts the text again.
     * `onText` returning false stops the call: the text so far, finish `"canceled"` and no `json`. A throw stops it
     * and is thrown.
     */
    stream(options: {
        prompt?: string; system?: string; messages?: { role: "user" | "assistant"; text: string }[];
        alias?: string; model?: string; feature?: string; tier?: "fast" | "balanced" | "thorough";
        schema?: MoquiMap | string; schemaName?: string;
        reasoning?: "none" | "low" | "medium" | "high" | "max"; maxOutput?: number; timeoutSeconds?: number;
        allowInTransaction?: boolean | "Y"; localOnly?: boolean; logContent?: boolean;
    }, onText: (textSoFar: string) => boolean | void): {
        text: string; json: unknown; modelId: string; finish: string; inputTokens: number;
        cachedInputTokens: number; outputTokens: number; cost: number | null; callIds: string[];
    };
    /**
     * One vector per text, in order, from the model's `/v1/embeddings`; a blank text throws. The model is `model`,
     * else the binding of `feature`.
     */
    embed(texts: string[] | string, options: { model?: string; feature?: string; allowInTransaction?: boolean | "Y" }): {
        vectors: number[][]; dimension: number; modelId: string; modelName: string;
    };
    /**
     * An image of `prompt` for the current user (the `ImageGenerate` permission) by the model bound to `image`, as the
     * bytes of a PNG; a refusal throws. `onStep` returning false stops the model: then null.
     */
    generateImage(options: {
        prompt: string; width?: number; height?: number; seed?: number; images?: Uint8Array | Uint8Array[]; purpose?: string;
        timeoutSeconds?: number; allowInTransaction?: boolean | "Y";
    }, onStep?: (step: number, steps: number) => boolean | void): {
        image: Uint8Array; mediaType: string; width: number; height: number; seed: number | null; steps: number | null;
        modelName: string; providerLabel: string; local: boolean; truncated: boolean;
    } | null;
    /**
     * What a call would take, with none made: `inputTokens` estimated from `text` (added to those given), and `cost`
     * with all of `maxOutput` written, null for a model with no prices.
     */
    estimate(options: {
        alias?: string; model?: string; feature?: string; tier?: "fast" | "balanced" | "thorough"; localOnly?: boolean;
        text?: string; inputTokens?: number; maxOutput?: number;
    }): {
        modelId: string; modelName: string; isLocal: boolean; contextWindow: number | null; inputTokens: number;
        cost: number | null;
    };
    /** Text of others as a prompt should have it, marked as untrusted. */
    untrusted(from: string, text: string): string;
    isEnabled(): boolean;
    /** Whether an agent's run made this call, by a tool of it, and no person or job. */
    inAgentRun(): boolean;
    /** The summary of `text` (the `summarize` AI task). */
    summarize(text: string, options?: { maxWords?: number; allowInTransaction?: boolean | "Y" }): string;
    /** The label of `text` among `labels` (the `classify` AI task). */
    classify(text: string, labels: string[], options?: { allowInTransaction?: boolean | "Y" }): string;
    /**
     * The values of `fields` (name to description) found in `text`, or in `file` (the `extract` AI task): an image or a
     * PDF, as the `driveId` and `path` of a file in Files that the current user may see, an uploaded file, or bytes.
     * `pages` are the PDF's pages to read (`"2"`, `"1-3"`; five at most).
     */
    extract(
        text: string | null, fields: { [name: string]: string },
        options?: {
            file?: { driveId: string; path: string } | Uint8Array | MoquiUploadedFile; pages?: string | number;
            allowInTransaction?: boolean | "Y";
        },
    ): MoquiMap;
    /** Starts a background agent run of `agentId` with `text` as the current user (needs AgentUse and AgentAdmin); its run id. */
    startRun(agentId: string, text: string): string;
}

// ---- server ec and sri during a screen render ----

/** `ec` while a server screen render is on the stack: the form-list keys of `ec.context` are set. */
interface MoquiRenderEc extends MoquiServerEc {
    readonly context: MoquiEcContext;
}

/** An element as generated screen code writes it. */
interface MoquiElement {
    name: string;
    attrs: Record<string, string>;
    text?: string;
    children?: MoquiElement[];
    parent?: MoquiElement | null;
}

interface MoquiScreenUrl {
    readonly path: string;
    readonly url: string;
    readonly pathWithParams: string;
    readonly readOnly: boolean;
    getPath(): string;
    getUrl(): string;
    getPathWithParams(): string;
    getUrlWithParams(extension?: string): string;
    getMinimalPathUrl(): string;
    isReadOnly(): boolean;
    isScreenUrl(): boolean;
    isTransition(): boolean;
    getTransitionMethod(): string;
    cloneUrlInstance(): MoquiScreenUrl;
    addParameter(name: string, value: unknown): MoquiScreenUrl;
    addParameters(parameters: MoquiMap): MoquiScreenUrl;
    removeParameter(name: string): MoquiScreenUrl;
    getParameterMap(): MoquiMap;
    getPassThroughParameterMap(): MoquiMap;
    /** The parameters that are page parameters of the URL's app root, with a value (docs/ui/Qvt-Client.md, "Page parameters"). */
    getPageParameterMap(): MoquiMap;
    /** What a link posts: its parameters, and in a row what the page itself was opened with (`moquiPageValues`), where a parameter the page declares has the row's value or the link names it. */
    getPostParameterMap(): MoquiMap;
    /** getUrlWithParams with getPostParameterMap's parameters, for a client that posts what the query says. */
    getPostUrlWithParams(): string;
    /** What a form in a row that posts to this URL has as `moquiPageValues`: what the page itself was opened with, for the parameters the page declares that are in names (the form's fields and hidden parameters) and the others the page has. null when there is nothing to say, also for a form in no row, but for the row form of a list (ofList), which may ask before its rows. */
    getFormPageValues(names: string[], ofList?: boolean): string | null;
}

interface MoquiScreenDefInfo {
    readonly location: string;
    readonly screenName: string;
    getLocation(): string;
    getScreenName(): string;
    getDefaultMenuName(): string;
}

interface MoquiMenuItem {
    name: string;
    title: string;
    url: string;
    disabled: boolean;
    inPath: boolean;
    image: string | null;
    imageType: string | null;
    hasParameters: boolean;
    hasRequiredParameters: boolean;
    /** The location of the item's screen. */
    location: string;
    menuIndex: number | null;
    /** The component of a `component://` location; empty otherwise. */
    component: string;
    /** The item's `menu-group` (else its screen's `default-menu-group`), localized: the caption of a run of items that share it; empty for none. */
    group: string;
}

interface MoquiFormListInfo {
    id: number;
    count: number;
}

/** `sri`: only while a server screen render is on the stack. Absent in actions that are not a render, and in the browser. */
interface MoquiScreenRenderer {
    readonly activeInCurrentMenu: boolean;
    write(text: string): void;
    getRenderMode(): string;
    /** The render is an agent's (an Assist screen session, the data tool, agent-apps) or runs inside one: an `ai-opt-out` field, section or screen writes its placeholder. */
    isAgentRender(): boolean;
    /** The screen rendering now stands at a preview's proposed text (a dev-aide change set, a screen-xml canvas): the macros write a placeholder for its render-mode text, qvt and templates. */
    isOverlaid(): boolean;
    /** The screen is about this record, for Entity Watch: those who have it open see each other, unless `viewers` is false. */
    watchRecord(entityName: string, id: string, viewers: boolean): void;
    /** The form and the view whose rows a request asks for on their own; null in any other render. */
    getListRows(): { formId: string; view: string } | null;
    /** What is written from here to `endListRows` is the answer to a request for the rows of a view. */
    startListRows(): void;
    endListRows(): void;
    doBoundaryComments(): boolean;
    encodeHtml(text: unknown): string;
    getActiveScreenDef(): MoquiScreenDefInfo;
    getScreenUrlInfo(): { targetScreen: MoquiScreenDefInfo; parentScreen: MoquiScreenDefInfo | null; extraPathNameList: string[] };
    sendRedirectAndStopRender(url: string): void;
    renderSection(name: string): string;
    renderSectionInclude(nameOrLocation: string): string;
    /** Whether a widget's `condition` attribute holds (a `container-box`), evaluated as a section's; a failed one is logged and its error written in the widget's place, and in a JSON (tui) render is returned as its text. */
    checkCondition(element: object): boolean | string;
    renderSubscreen(): string;
    renderIncludeScreen(location: string, shareScope?: string | boolean | null): string;
    renderText(location: string, template?: string | boolean | null): string;
    renderInlineText(body: string): string;
    getSectionIncludedNode(name: string): MoquiElement | null;
    once(key: string): boolean;
    pushContext(): void;
    popContext(): void;
    setInContext(element: MoquiElement): void;
    pushSingleFormMapContext(map: string | MoquiMap | null): void;
    getSingleFormMap(map: string | MoquiMap | null): MoquiMap;
    getFieldValue(field: MoquiElement, defaultValue?: string | null): unknown;
    getFieldValueString(widgetOrField: MoquiElement, defaultValue?: string | null, format?: string | null, type?: string | null): string;
    /** The value as plain text; with `sent`, as a hidden input sends it: a number the user's locale reads as the same one. */
    getFieldValuePlainString(field: MoquiElement, defaultValue?: string | null, sent?: boolean): string;
    getFieldValueClass(field: MoquiElement): string;
    getNamedValuePlain(name: string, form: MoquiElement): string;
    getFieldEntityValue(widget: MoquiElement): string;
    /** The value of a custom list or yes/no field as people read it: the labels of its options. */
    customFieldText(entityName: string, key: string, value: unknown): string;
    /**
     * Whether the user sees a custom field of the record that the expression `record` gives, on this screen or the one at
     * `screenPath`; with `mayChange`, whether they may change one.
     */
    hasCustomFields(entityName: string, record: string, screenPath?: string | null, mayChange?: boolean): boolean;
    getFieldOptions(widget: MoquiElement): Map<string, string>;
    getFieldValidation(subNode: MoquiElement): { classes: string; regexp?: string; message?: string };
    getFormNode(name: string): MoquiElement;
    getFormInstance(name: string): { formNode: MoquiElement; name: string; list: boolean };
    getFormHiddenParameters(form: MoquiElement): MoquiMap;
    openFormList(name: string): MoquiFormListInfo;
    startFormListRow(info: MoquiFormListInfo, index: number): void;
    endFormListRow(): void;
    /** The key fields of the entity whose values the rows are; empty for rows a script made. */
    formListKeyFields(info: MoquiFormListInfo): string[];
    safeCloseList(info: MoquiFormListInfo): void;
    formListColumnCharWidths(...args: unknown[]): unknown;
    buildUrl(target: string): MoquiScreenUrl;
    buildUrlFromTarget(target: string): MoquiScreenUrl;
    makeUrlByType(origUrl: string, urlType: string, element?: MoquiElement | null, expandTransitionUrl?: string | boolean | null): MoquiScreenUrl;
    getScreenUrlInstance(): MoquiScreenUrl;
    getCurrentScreenUrl(): MoquiScreenUrl;
    isAnchorLink(element: MoquiElement, url: MoquiScreenUrl): boolean;
    /** The `?v=` of a static file of this site at a path (`/js/WebrootVue.qvt.js`): the first 16 hex digits of its SHA-256, kept per file while its size and time hold; empty for a path that is not one. */
    assetVersion(path: string): string;
    getCurrentThemeId(): string;
    getThemeIconClass(text: string): string | null;
    getThemeValues(resourceTypeEnumId: string): string[];
    getMenuItems(path?: string, includeNonMenu?: boolean): MoquiMenuItem[];
    getMenuData(pathNames: string[]): MoquiMap[] | null;
    /** The `<shell-providers>` of the apps the user may open, `{apps: [{name, title, image, imageType, path, providers}]}`, only `kind` in each `providers` when given; kept per session. Those of the page's suite and of none, or with `everySuite` of all. */
    getShellProviders(kind?: "quickCreate" | "todaySources" | "paletteActions" | "paletteTypes" | "paletteSources" | "notificationTopics" | "keymaps" | "accountMenuItems" | "fileOpeners" | null, everySuite?: boolean): MoquiMap;
    appendToAfterScreenWriter(text: string): void;
    appendToScriptWriter(text: string): void;
    getAfterScreenWriterText(): string;
    getScriptWriterText(): string;
    staticUrl(text: string, urlType: string): { path: string; exists: boolean; isTransition: boolean; isScreen: boolean; readOnly: boolean; method: string };
    staticCheck(json: string): void;
    staticNote(kind: string, element: string, detail: string): void;
}

// ---- statics the generated script calls ----

/**
 * Java's helper classes, bound once per runtime, frozen, and read by their bare names when the context has no such
 * key (docs/dev/JS-Globals.md).
 */
interface MoquiObjectUtilities {
    /** Null, empty text, an empty list, set or map. */
    isEmpty(value: unknown): boolean;
    compare(field: unknown, operator: string, value?: unknown, toField?: unknown, format?: string | null, type?: string | null): boolean;
    basicConvert(value: unknown, type: string): unknown;
    /** SQL LIKE: `%` any run and `_` any one character. */
    compareLike(value: unknown, pattern: string): boolean;
    countChars(text: string, digits: boolean, letters: boolean, other: boolean): number;
    toPlainString(value: unknown): string | null;
    addNumbers(left: number | Decimal | null, right: number | Decimal | null): number | Decimal | null;
}

/** An XML element, as Java's `MNode`: from `MNode.parseText`, `MNode.parse`, `MNode.make` or a host call. */
interface MoquiNode {
    name: string;
    attributes: Record<string, string>;
    text?: string | null;
    childNodes: MoquiNode[];
    getName(): string;
    getText(): string | null;
    setText(text: string | null): MoquiNode;
    attribute(name: string): string | null;
    getAttributes(): Record<string, string>;
    setAttribute(name: string, value: string | null): MoquiNode;
    children(name?: string | null): MoquiNode[];
    first(name?: string | null): MoquiNode | null;
    hasChild(name: string): boolean;
    /** `append(name, attributes)` makes the child and gives it; `append(node)` adds a node. */
    append(nameOrNode: string | MoquiNode, attributes?: Record<string, string> | null): MoquiNode;
    /** The children of that name, or the one at an index; whether any went. */
    remove(nameOrIndex: string | number): boolean;
    deepCopy(): MoquiNode;
    depthFirst(matches: (node: MoquiNode) => boolean): MoquiNode[];
    breadthFirst(matches: (node: MoquiNode) => boolean): MoquiNode[];
    descendants(name: string): MoquiNode[];
    descendants(names: string[] | Set<string>): Record<string, MoquiNode[]>;
    toString(): string;
}

interface MoquiCollectionUtilities {
    /** Sets `{list}Count`, `{list}PageIndex`, `{list}PageSize`, `{list}PageMaxIndex`, `{list}PageRangeLow`, `{list}PageRangeHigh` on `context`. */
    paginateParameters(count: number, listName: string, context: MoquiMap): MoquiMap;
    getMapArrayListValues(list: MoquiMap[], field: string, skipNull: boolean): unknown[];
    /** The list ordered in place by the fields, `-` for descending; the list. */
    orderMapList<T extends MoquiMap[] | EntityList>(list: T, fields: string[]): T;
    paginateList(listName: string, pageListName: string | null, context: MoquiMap): void;
    /** The list keeps the maps that match every value, or with `exclude` drops them. */
    filterMapList(list: MoquiMap[] | EntityList, values: MoquiMap, exclude?: boolean): void;
    filterMapListByDate(list: MoquiMap[] | EntityList, fromField: string, thruField: string, moment?: TimestampInput | null, ignoreIfEmpty?: boolean): void;
    addToBigDecimalInMap(key: string, value: DecimalInput | null, map: MoquiMap): void;
    addToListInMap(key: string, value: unknown, map: MoquiMap): void;
    addToSetInMap(key: string, value: unknown, map: MoquiMap): void;
    addToMapInMap(keyOuter: string, keyInner: string, value: unknown, map: MoquiMap): void;
    addToBigDecimalInMapInMap(keyOuter: string, keyInner: string, value: DecimalInput | null, map: MoquiMap): void;
    /** The null entries removed, in nested maps and lists too; the map itself. */
    removeNullsFromMap<T extends MoquiMap>(map: T): T;
    /** The overrides put into base, nested maps merged and lists joined. */
    mergeNestedMap(base: MoquiMap, overrides: MoquiMap, overrideEmpty?: boolean): void;
    toHashMap(map: MoquiMap | null): MoquiMap;
    mapMatchesFields(map: MoquiMap | null, fields: MoquiMap): boolean;
    findFieldNestedMap(key: string, map: unknown): unknown;
    flattenNestedMap(map: MoquiMap): MoquiMap;
}

interface MoquiStringUtilities {
    encodeForXmlAttribute(text: unknown, addZeroWidthSpaces?: boolean): string;
    base64UrlEncode(text: string): string;
    base64UrlDecode(text: string): string;
    /** Standard base64 of a text's UTF-8 bytes, or of a `Uint8Array` or `ArrayBuffer` as it is. */
    base64Encode(value: string | Uint8Array | ArrayBuffer | null): string;
    /** The bytes of standard base64 text; white space is skipped and the padding may be left out. Throws on other text. */
    base64Decode(text: string): Uint8Array;
    camelCaseToPretty(text: string): string;
    prettyToCamelCase(text: string, firstUpper?: boolean): string;
    /** The whole number with zeros before it up to the length. */
    paddedNumber(number: number, desiredLength: number): string;
    /** Cut or padded to the length: `paddedString(input, length, rightPad)` or `paddedString(input, length, padChar, rightPad)`. */
    paddedString(input: string | null, desiredLength: number, padCharOrRightPad?: string | boolean, rightPad?: boolean): string;
    removeNonAlphaNumeric(text: string | null): string | null;
    replaceNonAlphaNumeric(text: string | null, replacement: string): string | null;
    /** Every character is a letter, a digit or one of `also`; with `marks` also a combining mark after a letter, digit or mark. */
    isAlphaNumeric(text: string, also?: string | null, marks?: boolean): boolean;
    findFirstNumber(text: string | null): string | null;
    getRandomString(length: number): string;
    pathStringToList(path: string, skipSegments?: number): string[];
    decodeFromXml(text: string | null): string | null;
    escapeElasticQueryString(query: string): string;
    toStringCleanBom(text: string): string;
    elasticQueryAutoWildcard(query: string, allFieldPrefix?: boolean): string;
    cleanHtml(text: string | null): string;
    cleanChatHtml(text: string | null): string;
    /** Markdown with its raw HTML cleaned to the safe set and the markdown around it kept. */
    cleanMarkdown(text: string | null): string;
    /** Whether text has a match of pattern, matched in linear time (the Rust `regex` syntax: no back-references or look-around); throws for a pattern over 1000 characters or one that does not compile. */
    regexTest(pattern: string, text: string | null, ignoreCase?: boolean | null): boolean;
    /** Text with each character of each match of pattern replaced by mask's first character (`*` by default), matched as regexTest matches. */
    regexMask(pattern: string, text: string | null, mask?: string | null, ignoreCase?: boolean | null): string;
    /** Text with each `<...>` replaced (by nothing by default), in linear time: text to show or search, not cleaned HTML. */
    stripTags(text: string | null, replacement?: string | null): string;
    /** Text with each closed `<style>` and `<script>` element replaced, its content too, in linear time. */
    stripStyleScript(text: string | null, replacement?: string | null): string;
    urlEncodeIfNeeded(text: string | null): string;
    encodeAsciiFilename(filename: string | null): string;
    /** A formatter of a mask (`#` digit, `U`/`L` letter, `A` letter or digit, `?` letter, `H` hex, `*` any), or null for no mask. */
    masker(mask: string | null, placeholder?: string | null): { valueToString(value: unknown): string } | null;
    getYearList(...args: unknown[]): unknown[];
    numberToWords(number: number, useAnd?: boolean): string;
    numberToWordsWithDecimal(number: unknown): string;
}

interface MoquiWebUtilities {
    encodeHtml(text: unknown): string;
    encodeHtmlJsSafe(text: unknown): string;
    fieldValuesEncodeHtmlJsSafe(values: unknown): string;
    ipMatches(patterns: string, address: string): boolean;
    isSafeSinglePathSegment(segment: string): boolean;
    isSameOriginRedirect(url: string, host?: string | null): boolean;
    lastPathSegment(path: string): string;
    /** Why a scheduled report may not be saved at the location (outside the report save-roots, a .., a component, the conf or a .env file), or null. */
    reportSaveLocationProblem(location: string): string | null;
    /** The parts of a URL as an outbound call reads it, or null for text that is not an absolute URL. The host is in
     * lower case, with no brackets; the port is the scheme's default when none is written. */
    urlParts(text: string | null | undefined): {
        scheme: string;
        host: string | null;
        port: number | null;
        path: string;
        query: string | null;
        userInfo: string | null;
    } | null;
    isRestrictedGenericEntity(entityName: string): boolean;
    /** isRestrictedGenericEntity, or an entity only its own services write: a generic tool's write refuses it. With a
     * field name, also a field no generic write takes: a password field, or an identity field of UserAccount. */
    isGenericWriteRefused(entityName: string, fieldName?: string): boolean;
    /** What EntityValue.getPlainValueMap gives, as a generic tool shows it: no password field, `<field>IsSet` for an
     * encrypted one, the custom fields the user sees, and no record of an entity those tools do not read. */
    genericRecord(plainValueMap: MoquiMap | null): MoquiMap | null;
    /** The response text of a POST of the body, or of a GET with none. */
    simpleHttpStringRequest(location: string, requestBody?: string | null, contentType?: string | null): string | null;
    /** The response text of a POST of the parameters as a form. */
    simpleHttpMapRequest(location: string, parameters: MoquiMap): string | null;
}

// ---- the unwrapped projection ----

/**
 * `ContextJavaUtil.unwrapMap`: plain maps, a decimal as a string, a timestamp as ISO-8601 text, an entity value as its
 * field map, an entity list as a list of those maps. A find, `ec`, `sri` and functions are dropped.
 * This is the JSON, the locked-down template, and the browser shape.
 */
type MoquiUnwrap<T> = T extends Decimal
    ? string
    : T extends Timestamp
      ? Timestamp
      : T extends string | number | boolean | null | undefined
        ? T
        : T extends EntityValue<infer N>
          ? MoquiPlain<N>
          : T extends EntityList<infer N>
            ? MoquiPlain<N>[]
            : T extends EntityFind<string> | MoquiServerEc | MoquiScreenRenderer | ((...args: never[]) => unknown)
              ? never
              : T extends readonly (infer U)[]
                ? MoquiUnwrap<U>[]
                : T extends object
                  ? MoquiUnwrapMap<T>
                  : unknown;
type MoquiUnwrapMap<T> = {
    [K in keyof T as [MoquiUnwrap<T[K]>] extends [never] ? never : K]: MoquiUnwrap<T[K]>;
};
/** An entity value as plain data: its field map. */
type MoquiPlain<N extends string> = { [K in MoquiFieldName<N>]?: MoquiUnwrap<MoquiFields<N>[K]> | null };

// ---- screens ----

/** Filled by the generated `screens.d.ts`. */
interface MoquiScreenContexts {}
interface MoquiScreenPackages {}
interface MoquiFormListPackages {}

// ---- the browser host and the server-static qvt package ----

/** The restricted `ec` of a server-static qvt screen in the browser. Any other member throws there. */
interface MoquiBrowserEc {
    readonly l10n: {
        localize(text: string): string;
        format(value: unknown, pattern?: string | null): string;
        formatCurrency(amount: unknown, uomId?: string | null, fractionDigits?: number | null): string;
        formatCurrencyNoSymbol(amount: unknown, uomId?: string | null, fractionDigits?: number | null): string;
    };
    readonly user: {
        readonly userId: string | null;
        readonly username: string | null;
        readonly locale: string;
        readonly timeZone: string;
        readonly userAccount: {
            partyId?: string | null;
            emailAddress?: string | null;
            userFullName?: string | null;
            locale?: string | null;
            timeZone?: string | null;
        } | null;
        getPreference(key: string): string | null;
    };
    readonly resource: {
        /** The template carries a table of functions by expression text; the browser has no eval. */
        expand(text: string, table?: Record<string, () => unknown>): string;
        expandNoL10n(text: string, table?: Record<string, () => unknown>): string;
    };
}

/** A drop-down option the server resolved: `mqOpt_{form}_{field}_{sub}_{widget}`. */
interface MoquiOption {
    value: string;
    label: string;
}

type MoquiPageKey<L extends string> = `${L}${MoquiPageSuffix}`;
/** The plain projection with credential names removed at any depth, as `stripCredentialParameters` removes them. */
type MoquiStripped<T> = T extends readonly (infer U)[]
    ? MoquiStripped<U>[]
    : T extends string | number | boolean | null | undefined
      ? T
      : T extends object
        ? { [K in keyof T as K extends string ? (Lowercase<K> extends MoquiCredentialName ? never : K) : K]: MoquiStripped<T[K]> }
        : T;

/**
 * `GET {screen}/actions`: the context after data prep, unwrapped, credentials stripped, the lists and page keys of every
 * form-list removed (`L`), plus the `mqExtra_{form}` maps of the form-singles (`X`). Keys the generator cannot prove are unknown.
 * Each key is optional: the server sends only the names the screen's compiled template reads, `hideNav` and the
 * `client-context` names of its actions elements.
 */
type MoquiScreenPackage<C, L extends string, X> = MoquiStripped<
    MoquiUnwrapMap<{ [K in keyof C as K extends L | MoquiPageKey<L> ? never : K]: C[K] }>
> &
    X & { [name: string]: unknown };

/** `GET {screen}/actions/{formName}`: the rows, the page keys, the header values, the option lists. */
type MoquiFormListPackage<L extends string, R, X> = { [K in L]: MoquiStripped<R>[] } & {
    [K in MoquiPageKey<L>]?: number;
} & {
    orderByField?: string;
    pageIndex?: number | string;
    pageSize?: number | string;
    formListFindId?: string;
} & X;

/** The scope a server-static template expression sees: the package and the browser `ec`. */
type MoquiStaticScope<P> = P & { readonly ec: MoquiBrowserEc };

// ---- model scripts: ec.ml (docs/dev/JS-ML.md) ----

/** A model script's restricted `ec`: the machine learning engine and the logger only. Any other member is absent. */
interface MoquiMlEc {
    readonly ml: MoquiMl;
    readonly logger: MoquiMlLogger;
}

/** `ec.logger` of a model script: the arguments joined with spaces (a tensor prints its shape, dtype and device). */
interface MoquiMlLogger {
    trace(...parts: unknown[]): void;
    debug(...parts: unknown[]): void;
    info(...parts: unknown[]): void;
    warn(...parts: unknown[]): void;
    error(...parts: unknown[]): void;
}

/** PyTorch's dtype names (`bool` is `uint8`), and candle's. */
type MoquiMlDType =
    | "float32" | "float" | "float16" | "half" | "bfloat16" | "float64" | "double"
    | "int64" | "long" | "int32" | "int" | "int16" | "short" | "uint8" | "bool" | "uint32"
    | "f32" | "f16" | "bf16" | "f64" | "i64" | "i32" | "i16" | "u8" | "u32";
/** `cpu`, `metal`, `metal:1`, `cuda`, `cuda:1` or `auto`. */
type MoquiMlDevice = string;
type MoquiMlPlace = { dtype?: MoquiMlDType; device?: MoquiMlDevice };
/** Dims as numbers or one array: `x.view(2, 3)` or `x.view([2, 3])`; `-1` is inferred. */
type MoquiMlDims = number[] | readonly number[];
type MoquiMlNumberList = number[] | ArrayLike<number> | MoquiTensor;
type MoquiMlTypedArray =
    | Float32Array | Float64Array | Int32Array | Int16Array | Uint8Array | Uint32Array | BigInt64Array;
type MoquiMlData = MoquiMlTypedArray | ArrayBuffer | number | boolean | MoquiMlNested | MoquiTensor;
interface MoquiMlNested extends Array<number | boolean | MoquiMlNested> {}
/** A binary operation's other side. */
type MoquiMlOperand = MoquiTensor | number | boolean;
/** `[values, indices]` that also reads as `.values` and `.indices`, as PyTorch's named tuples. */
type MoquiMlPair = [MoquiTensor, MoquiTensor] & { readonly values: MoquiTensor; readonly indices: MoquiTensor };
type MoquiMlDimArg = number | number[] | null | undefined;

/** A tensor: PyTorch's `Tensor` methods on a candle tensor. Methods never change the receiver. */
interface MoquiTensor {
    readonly shape: number[];
    readonly dtype: string;
    readonly device: string;
    readonly ndim: number;
    dim(): number;
    numel(): number;
    size(): number[];
    size(dim: number): number;
    to(dtypeOrDevice: MoquiMlDType | MoquiMlDevice | MoquiMlPlace | MoquiTensor, other?: MoquiMlDType | MoquiMlDevice): MoquiTensor;
    float(): MoquiTensor;
    half(): MoquiTensor;
    bfloat16(): MoquiTensor;
    double(): MoquiTensor;
    long(): MoquiTensor;
    int(): MoquiTensor;
    bool(): MoquiTensor;
    contiguous(): MoquiTensor;
    is_contiguous(): boolean;
    clone(): MoquiTensor;
    detach(): MoquiTensor;
    /** Frees the tensor's storage now; any later method of it throws. */
    dispose(): void;
    toString(): string;
    // out
    /** The elements, row-major, as a typed array of their kind (half precision as Float32Array, int64 as BigInt64Array). */
    to_array(): MoquiMlTypedArray;
    item(): number;
    tolist(): any;
    // shape
    view(...dims: number[]): MoquiTensor;
    view(dims: MoquiMlDims): MoquiTensor;
    reshape(...dims: number[]): MoquiTensor;
    reshape(dims: MoquiMlDims): MoquiTensor;
    transpose(dim0: number, dim1: number): MoquiTensor;
    t(): MoquiTensor;
    permute(...dims: number[]): MoquiTensor;
    permute(dims: MoquiMlDims): MoquiTensor;
    unsqueeze(dim: number): MoquiTensor;
    squeeze(dim?: number | number[]): MoquiTensor;
    expand(...dims: number[]): MoquiTensor;
    expand(dims: MoquiMlDims): MoquiTensor;
    repeat(...repeats: number[]): MoquiTensor;
    repeat(repeats: MoquiMlDims): MoquiTensor;
    flatten(start_dim?: number, end_dim?: number): MoquiTensor;
    chunk(chunks: number, dim?: number): MoquiTensor[];
    split(split_size_or_sections: number | number[], dim?: number): MoquiTensor[];
    flip(...dims: number[]): MoquiTensor;
    flip(dims: MoquiMlDims): MoquiTensor;
    roll(shifts: number | number[], dims?: number | number[]): MoquiTensor;
    // indexing
    narrow(dim: number, start: number, length: number): MoquiTensor;
    select(dim: number, index: number): MoquiTensor;
    /** `x[:, start:end:step]` along `dim`, Python's bounds (negative from the end, clamped). Ours. */
    slice(dim: number, start?: number | null, end?: number | null, step?: number): MoquiTensor;
    index_select(dim: number, index: MoquiTensor): MoquiTensor;
    gather(dim: number, index: MoquiTensor): MoquiTensor;
    scatter(dim: number, index: MoquiTensor, src: MoquiTensor | number): MoquiTensor;
    scatter_add(dim: number, index: MoquiTensor, src: MoquiTensor | number): MoquiTensor;
    masked_fill(mask: MoquiTensor, value: number | MoquiTensor): MoquiTensor;
    tril(diagonal?: number): MoquiTensor;
    triu(diagonal?: number): MoquiTensor;
    where(condition: MoquiTensor, other: MoquiMlOperand): MoquiTensor;
    // math
    add(other: MoquiMlOperand): MoquiTensor;
    sub(other: MoquiMlOperand): MoquiTensor;
    mul(other: MoquiMlOperand): MoquiTensor;
    div(other: MoquiMlOperand): MoquiTensor;
    pow(exponent: MoquiMlOperand): MoquiTensor;
    maximum(other: MoquiMlOperand): MoquiTensor;
    minimum(other: MoquiMlOperand): MoquiTensor;
    matmul(other: MoquiTensor): MoquiTensor;
    exp(): MoquiTensor;
    log(): MoquiTensor;
    sqrt(): MoquiTensor;
    rsqrt(): MoquiTensor;
    sin(): MoquiTensor;
    cos(): MoquiTensor;
    tanh(): MoquiTensor;
    sigmoid(): MoquiTensor;
    erf(): MoquiTensor;
    reciprocal(): MoquiTensor;
    abs(): MoquiTensor;
    neg(): MoquiTensor;
    square(): MoquiTensor;
    sign(): MoquiTensor;
    floor(): MoquiTensor;
    ceil(): MoquiTensor;
    /** Ties to even, as PyTorch. */
    round(): MoquiTensor;
    relu(): MoquiTensor;
    clamp(min?: number | null, max?: number | null): MoquiTensor;
    clamp(bounds: { min?: number; max?: number }): MoquiTensor;
    sum(dim?: MoquiMlDimArg, keepdim?: boolean): MoquiTensor;
    sum(options: { dim?: MoquiMlDimArg; keepdim?: boolean }): MoquiTensor;
    mean(dim?: MoquiMlDimArg, keepdim?: boolean): MoquiTensor;
    mean(options: { dim?: MoquiMlDimArg; keepdim?: boolean }): MoquiTensor;
    std(dim?: MoquiMlDimArg, unbiased?: boolean, keepdim?: boolean): MoquiTensor;
    std(dim: MoquiMlDimArg, options: { correction?: number; unbiased?: boolean; keepdim?: boolean }): MoquiTensor;
    var(dim?: MoquiMlDimArg, unbiased?: boolean, keepdim?: boolean): MoquiTensor;
    var(dim: MoquiMlDimArg, options: { correction?: number; unbiased?: boolean; keepdim?: boolean }): MoquiTensor;
    norm(p?: number | "fro", dim?: MoquiMlDimArg, keepdim?: boolean): MoquiTensor;
    max(): MoquiTensor;
    max(other: MoquiTensor): MoquiTensor;
    max(dim: number, keepdim?: boolean): MoquiMlPair;
    min(): MoquiTensor;
    min(other: MoquiTensor): MoquiTensor;
    min(dim: number, keepdim?: boolean): MoquiMlPair;
    argmax(dim?: number | null, keepdim?: boolean): MoquiTensor;
    argmin(dim?: number | null, keepdim?: boolean): MoquiTensor;
    cumsum(dim: number): MoquiTensor;
    softmax(dim: number): MoquiTensor;
    log_softmax(dim: number): MoquiTensor;
    topk(k: number, dim?: number, largest?: boolean, sorted?: boolean): MoquiMlPair;
    sort(dim?: number, descending?: boolean): MoquiMlPair;
    sort(options: { dim?: number; descending?: boolean }): MoquiMlPair;
    argsort(dim?: number, descending?: boolean): MoquiTensor;
    multinomial(num_samples: number, replacement?: boolean, options?: { seed?: number }): MoquiTensor;
    multinomial(num_samples: number, options: { replacement?: boolean; seed?: number }): MoquiTensor;
    eq(other: MoquiMlOperand): MoquiTensor;
    ne(other: MoquiMlOperand): MoquiTensor;
    gt(other: MoquiMlOperand): MoquiTensor;
    ge(other: MoquiMlOperand): MoquiTensor;
    lt(other: MoquiMlOperand): MoquiTensor;
    le(other: MoquiMlOperand): MoquiTensor;
}

/** A checkpoint's tensors by their own names, seen through a prefix. */
interface MoquiMlStateDict {
    readonly format: "safetensors" | "gguf" | "tensors";
    readonly dtype: string;
    readonly device: string;
    /** The quantization the load makes of its linear weights (`q8_0` on candle's CPU); `null` elsewhere. */
    readonly quantize: "q8_0" | "q4_k" | null;
    get(name: string): MoquiTensor;
    has(name: string): boolean;
    is_quantized(name: string): boolean;
    shape(name: string): number[];
    keys(): string[];
    prefix(prefix: string): MoquiMlStateDict;
    /** safetensors' `__metadata__`, or a GGUF's keys; one key's value when named. */
    meta(): Record<string, unknown>;
    meta(key: string): unknown;
    /** The `config.json` (transformers' names) a llama, Qwen2 or Qwen3 GGUF's metadata stands for; else null. */
    config(): Record<string, unknown> | null;
}

interface MoquiMlTokenizer {
    readonly vocab_size: number;
    /** `split_special_tokens`: a special token's text in `text` is encoded as ordinary text (untrusted text). */
    encode(text: string, options?: { add_special_tokens?: boolean; split_special_tokens?: boolean }): Int32Array;
    decode(ids: MoquiMlNumberList, options?: { skip_special_tokens?: boolean }): string;
    token_to_id(token: string): number | null;
    id_to_token(id: number): string | null;
    /** The text of every added token, special or not, by id: what an encode turns into those tokens anywhere. */
    readonly added_tokens: string[];
}

interface MoquiMlKVCache {
    readonly k: MoquiTensor | null;
    readonly v: MoquiTensor | null;
    readonly length: number;
    readonly max_len: number;
    /** The positions the buffers have room for. */
    readonly capacity: number;
    /** The bytes of the key and value buffers. */
    readonly bytes: number;
    /** Appends along the cache's dim; the keys and values of every position so far. */
    append(k: MoquiTensor, v: MoquiTensor): [MoquiTensor, MoquiTensor];
    /** `in_place`: append into the same buffers (no view past `length` is held). */
    truncate(length: number, options?: { in_place?: boolean }): void;
    reset(): void;
    clone(): MoquiMlKVCache;
}

interface MoquiMlSampleOptions {
    temperature?: number;
    top_k?: number;
    top_p?: number;
    /** Drop a token under `min_p` times the most probable one's probability (after top_p). */
    min_p?: number;
    repetition_penalty?: number;
    /** vLLM's: subtracted from the logit of each token in `history`. */
    presence_penalty?: number;
    /** The tokens so far, for the repetition and presence penalties: one list, or one per row. */
    history?: MoquiMlNumberList | MoquiMlNumberList[];
    seed?: number;
}

interface MoquiMlSampler {
    sample(logits: MoquiTensor, options?: MoquiMlSampleOptions): number | number[];
}

/** Output held to a JSON schema, or to a tool call, by a mask on a step's logits. */
interface MoquiMlGrammar {
    /** Whether the value is complete (only whitespace may follow). */
    readonly done: boolean;
    /** The logits `(..., vocab)` with every token the grammar does not allow next at minus infinity. */
    mask(logits: MoquiTensor): MoquiTensor;
    /** Takes a token as the next output; false, the state unchanged, when it is not allowed. */
    accept(id: number): boolean;
    accept_text(text: string): boolean;
    reset(): void;
}

/** Mistral 5 Nano on a single GGUF or two ordered shards. */
interface MoquiMlNemoChonk {
    readonly plan: string;
    tokenizer(): MoquiMlTokenizer;
    meta(name: string): unknown;
    held(): Omit<ReturnType<MoquiMlQwen4["held"]>, "aside">;
    context(seed: number): MoquiMlNemoChonkContext;
}

interface MoquiMlNemoChonkContext {
    readonly position: number;
    prefill(ids: ArrayLike<number>, poll: () => boolean | void): MoquiTensor | null;
    /** The drafts for the next step that pay, by what was kept of this reply's so far. */
    drafts(most: number): number;
    step(anchor: number, history: ArrayLike<number>, options: MoquiMlSampleOptions & { drafts?: number }): number[];
    snapshot(): MoquiMlNemoChonkContext;
    park(): number;
    resume(seed?: number): void;
    dispose(): void;
}

/** A word TinyASR heard: its times in seconds, and `join` when it goes on from the one before with no space. */
interface MoquiMlHeardWord {
    text: string;
    start: number;
    end: number;
    join: boolean;
}

interface MoquiMlHearOptions {
    language: string;
    beam?: number;
    /** Words and names it should prefer. */
    phrases?: string[];
}

/** What a live transcription heard since the last push: the pieces that no longer change, and the open one (null: unchanged). */
interface MoquiMlHeard {
    committed: MoquiMlHeardWord[][];
    open: MoquiMlHeardWord[] | null;
}

interface MoquiMlTinyAsrStream {
    push(pcm: Float32Array | Int16Array): MoquiMlHeard;
    finish(): MoquiMlHeard;
    dispose(): void;
}

/** TinyASR, speech to text on the CPU (a build with small-speech). Audio is mono at 16 kHz. */
interface MoquiMlTinyAsr {
    readonly languages: string[];
    detect(pcm: Float32Array | Int16Array): { language: string; probability: number } | null;
    transcribe(
        pcm: Float32Array | Int16Array,
        options: MoquiMlHearOptions,
        onPiece: (words: MoquiMlHeardWord[]) => boolean | void,
    ): void;
    open(options: MoquiMlHearOptions & { low_cpu?: boolean }): MoquiMlTinyAsrStream;
}

/** Silero's voice activity detector (a build with small-speech). Audio is mono at 16 kHz. */
interface MoquiMlVoiceDetector {
    /** A sound of its own. `push` gives how likely a voice is, the most of the 32 ms windows that end in `pcm`, or null when none does. */
    open(): { push(pcm: Float32Array | Int16Array): number | null };
}

/** Phonon, English text to speech on the CPU (a build with small-speech). */
interface MoquiMlPhonon {
    readonly sample_rate: number;
    add_voice(name: string, file: string): void;
    /** Whether the speech came to its end; false when `onAudio` answered false. */
    speak(
        text: string,
        options: { voice: string; temperature?: number; seed?: number; max_tokens?: number },
        onAudio: (pcm: Float32Array) => boolean | void,
    ): boolean;
}

/** Pocket TTS, one language's text to speech on the CPU (a build with small-speech). */
interface MoquiMlPocketTts {
    readonly sample_rate: number;
    add_voice(name: string, file: string): void;
    count_tokens(text: string): number;
    speak(
        text: string,
        options: { voice: string; temperature?: number; seed?: number; frames_after_end?: number },
        onAudio: (pcm: Float32Array) => boolean | void,
    ): "end" | "max_frames" | "stopped";
}

/** Muse Glimmer 1.5. Contexts share immutable weights and keep separate attention caches. */
interface MoquiMlGlimmer {
    readonly pipeline: boolean;
    readonly plan: string;
    readonly vision: boolean;
    image_tokens(bytes: Uint8Array): number;
    encode(bytes: Uint8Array): MoquiTensor;
    readonly contexts: number;
    tokenizer(): MoquiMlTokenizer;
    meta(name: string): unknown;
    held(): Omit<ReturnType<MoquiMlQwen4["held"]>, "aside">;
    context(seed: number): MoquiMlGlimmerContext;
    step(
        contexts: MoquiMlGlimmerContext[],
        anchors: number[],
        options: (MoquiMlSampleOptions & { drafts?: number })[],
        histories: number[][]
    ): number[][];
}

interface MoquiMlGlimmerContext {
    prefill(ids: ArrayLike<number>, poll: () => boolean | void): MoquiTensor | null;
    readonly position: number;
    forward(ids: ArrayLike<number>, embeds?: MoquiTensor, offset?: number, length?: number): MoquiTensor;
    step(anchor: number, options: MoquiMlSampleOptions & { drafts?: number }, history: ArrayLike<number>): number[];
    /** A parked, independent copy of the current prefix, including the draft caches. */
    snapshot(): MoquiMlGlimmerContext;
    park(): number;
    resume(seed?: number): void;
    dispose(): void;
}

/** Qwen4, or a Qwen3.5 MoE, whole in Rust (`ml/qwen4.js`): placed by its own plan over the GPUs and the RAM. */
interface MoquiMlQwen4 {
    /** What its plan put where. */
    readonly plan: string;
    /** The tokens its attention cache is sized for. */
    readonly context_length: number;
    /** The contexts its plan left room for on the device. */
    readonly contexts: number;
    /**
     * What it holds now: the bytes of its weights borrowed from a map of the body (its experts in RAM), its bytes on each
     * GPU, what `make_room` could free there (`movable`), what its steps need free beside that (`steps`) and what must be
     * free for `move_back` to bring a layer (`back`, 0 with none to), and how many layers' experts are in RAM for want of
     * room on their GPU.
     */
    held(): {
        mapped_bytes: number;
        gpus: { device: string; bytes: number; movable: number; steps: number; back: number }[];
        aside: { layers: number; of: number };
    };
    /** Moves layers' experts to RAM until `bytes` of the GPU are free; how many moved. */
    make_room(device: string, bytes: number): number;
    /** Brings one such layer back where that leaves `keep` bytes more than its steps need; whether one came. */
    move_back(device: string, keep: number): boolean;
    /** Whether it has its multi-token prediction block. */
    readonly mtp: boolean;
    /** Where its vision tower is, in words, or null without one. */
    readonly vision: string | null;
    /** The token a prompt has once for each of an image's, or null where the body takes no images. */
    readonly image_token: number | null;
    /**
     * An image from its embeddings `(rows * cols, width)`, one row for each of its tokens, and its identity: `hash`, 64
     * hexadecimal digits that no other image has. With `null` the embeddings come later (`fill`).
     */
    image(embeds: MoquiTensor | null, options: { rows: number; cols: number; hash: string }): MoquiMlQwen4Image;
    /**
     * Tokens laid out another way, a picture with its marks or a sound: `positions`, the time, row and column of each from
     * the position the first would have as text; `advance`, the positions they take (one a token by default); and
     * `embedded`, which of them are image tokens with an embedding, as pairs from and to (all by default).
     */
    image(
        embeds: MoquiTensor | null,
        options: { positions: ArrayLike<number>; advance?: number; embedded?: ArrayLike<number>; hash: string },
    ): MoquiMlQwen4Image;
    /**
     * An image of a PNG, JPEG, GIF or WebP file, named and sized now and encoded by the vision tower (the option
     * `vision`, its file) when a prompt that has it is run or queued. Throws `image refused: ...` for one it does not read.
     */
    encode(bytes: Uint8Array): MoquiMlQwen4Image;
    /** About the seconds an image of `tokens` takes to encode where the tower runs on the CPU; null on a GPU. */
    vision_seconds(tokens: number): number | null;
    /** Whether `value` is a `Qwen4Image`: an object that only looks like one is not. */
    is_image(value: unknown): boolean;
    /** A value of the body's GGUF metadata. */
    meta(key: string): unknown;
    /** The body's tokenizer. */
    tokenizer(): MoquiMlTokenizer;
    /** A context for the context length, its caches allocated now. */
    context(options?: { seed?: number }): MoquiMlQwen4Context;
    /**
     * A step of each of several contexts (their own caches), the model run once over all: each one's tokens. A context
     * with a prompt queued runs a piece of it and gives none.
     */
    step(
        contexts: MoquiMlQwen4Context[],
        options?: (MoquiMlSampleOptions & { drafts?: number }) | (MoquiMlSampleOptions & { drafts?: number })[],
    ): number[][];
}

/** An image as Qwen4's decoder takes it. */
interface MoquiMlQwen4Image {
    /** Its identity: two images of a size have the same tokens, so nothing is found by the tokens alone. */
    readonly hash: string;
    /** Null where its tokens' positions were given. */
    readonly rows: number | null;
    readonly cols: number | null;
    /** The tokens it takes in a prompt: `rows * cols`, or one for each position given. */
    readonly tokens: number;
    /** Gives one made with none its embeddings, before a prompt that has it is run or queued. */
    fill(embeds: MoquiTensor): void;
    /** A turn of about `ms` at encoding it (all of it with none given): whether it is encoded. */
    run(ms?: number): boolean;
}

/** Where a prompt's images are: each one's first token, its place in the prompt's ids. */
type MoquiMlQwen4ImageSpans = { start: number; image: MoquiMlQwen4Image }[];

/** An image a context holds: its place in the context's tokens, its size in tokens and its identity. */
type MoquiMlQwen4HeldImage = { start: number; tokens: number; rows: number | null; cols: number | null; hash: string };

/** A sequence of a Qwen4 model: the tokens run, and the one decided after them. */
interface MoquiMlQwen4Context {
    /** The tokens run. */
    readonly tokens: number[];
    /** The token decided and not yet run, or null. */
    readonly pending: number | null;
    readonly length: number;
    readonly max_len: number;
    /** The block's drafting so far. */
    readonly stats: { steps: number; drafted: number; accepted: number };
    /** The queued prompt's tokens not run yet. */
    readonly queued: number;
    /** The images among `tokens`; with them, what the context holds. */
    readonly images: MoquiMlQwen4HeldImage[];
    /** Whether its prompt was dropped inside an image: nothing goes on from it. */
    readonly inside_image: boolean;
    /**
     * Runs tokens after the context's (what is queued first), `images` among them. Refuses an image token that is no
     * image's, and an image whose tokens are not there.
     */
    prefill(ids: ArrayLike<number>, images?: MoquiMlQwen4ImageSpans): void;
    /** Queues tokens after the context's, as `prefill` takes them: a prompt its steps run a piece at a time. */
    queue(ids: ArrayLike<number>, images?: MoquiMlQwen4ImageSpans): void;
    /** Throws what `queue` would of a whole prompt, before its first piece is queued. */
    check(ids: ArrayLike<number>, images?: MoquiMlQwen4ImageSpans): void;
    /**
     * How many of its `tokens` the prompt `ids` with `images` starts with, images and all, never a part of one. The
     * prompt goes on from the context when that is all of them.
     */
    common(ids: ArrayLike<number>, images?: MoquiMlQwen4ImageSpans): number;
    /** Lets go of its states and its hold on the caches; it takes no token after. */
    dispose(): void;
    /** Drops the queued tokens (a call stopped in its prompt). */
    drop_queued(): void;
    /** The drafts for the next step that pay, by what was kept of this reply's so far. */
    drafts(most: number): number;
    /** Decides the next tokens: one, or the kept drafts and the token after them. */
    step(options?: MoquiMlSampleOptions & { drafts?: number }): number[];
    /** The next token's logits `(vocab,)`, for a caller choosing it. */
    logits(): MoquiTensor;
    /** The state of the last token run `(1, width)`, as the output head reads it. */
    hidden(): MoquiTensor;
    /** The caller's choice of the next token, after `logits()`. */
    accept(id: number): void;
    drop_pending(): void;
    /** A new reply: its draws seeded, its drafts counted anew. */
    reseed(seed: number): void;
    /** This context as it stands, sharing its caches: only one of them goes on. */
    snapshot(): MoquiMlQwen4Context;
    /** This context copied to host memory; `sharing`, one parked with it, lends its copy of the caches where it can. */
    park(sharing?: MoquiMlQwen4Parked): MoquiMlQwen4Parked;
}

/** A Qwen4 context parked in host memory. */
interface MoquiMlQwen4Parked {
    readonly tokens: number[];
    /** The images among them. */
    readonly images: MoquiMlQwen4HeldImage[];
    /** As its context's `common`. */
    common(ids: ArrayLike<number>, images?: MoquiMlQwen4ImageSpans): number;
    readonly pending: number | null;
    readonly length: number;
    /** Host bytes of its own: its states, pending pairs and logits. */
    readonly bytes: number;
    /** Host bytes of its caches' copy, which another parked with it may share. */
    readonly cache_bytes: number;
    shares_caches(other: MoquiMlQwen4Parked): boolean;
    /** The context back on the device, in `slot`'s caches (it shares them as a snapshot does). */
    resume(slot: MoquiMlQwen4Context): MoquiMlQwen4Context;
}

interface MoquiMlGrammarTool {
    name: string;
    parameters?: Record<string, unknown> | null;
}

/** A layer of `ec.ml.nn`. */
interface MoquiMlModule {
    readonly weight: MoquiTensor | null;
    readonly bias: MoquiTensor | null;
    forward(x: MoquiTensor): MoquiTensor;
}

interface MoquiMlLinear extends MoquiMlModule {
    /** The Linear of only the outputs `ids` (a vocabulary's few rows of an output head); a quantized weight's rows as they are. */
    rows(ids: MoquiMlNumberList): MoquiMlLinear;
}

interface MoquiMlLSTM {
    forward(x: MoquiTensor, state?: [MoquiTensor, MoquiTensor]): [MoquiTensor, [MoquiTensor, MoquiTensor]];
}

/** A pre-norm decoder layer (Llama, Qwen2, Qwen3, Mistral) in one call. */
interface MoquiMlDecoderLayer {
    readonly weight: null;
    readonly bias: null;
    /** `h (batch, seq, hidden)` to the next hidden state, appending to `cache` when given. */
    forward(
        h: MoquiTensor,
        options: {
            /** The rotary angles' cos and sin, `(seq, n)` or `(batch, seq, n)`, per pair or full width. */
            cos: MoquiTensor;
            sin: MoquiTensor;
            /** How cos and sin are laid out; without it the width tells (full when it is the head size). */
            layout?: "pairs" | "full";
            cache?: MoquiMlKVCache | null;
            /** Over the cache and the new positions, broadcastable to `(batch, heads, seq, past + seq)`. */
            attn_mask?: MoquiTensor | null;
            /** A longer prefill attends in chunks of this many queries; 0 for one. */
            chunk?: number;
            style?: "half" | "interleaved";
        }
    ): MoquiTensor;
}

type MoquiMlDecoderLayerOptions = {
    heads: number;
    kv_heads?: number;
    head_dim?: number;
    eps?: number;
    act?: "silu" | "gelu" | "gelu_tanh";
    /** The query projection gives a gate beside each head's query (Qwen3.5's). */
    gated?: boolean;
    /** What the norms' weights are held less (1 for Qwen3.5's). */
    norm_offset?: number;
    /** Other names for the parts under the prefix, by the Hugging Face names (`q_proj`, `input_layernorm` ...). */
    names?: Record<string, string>;
};

/** A pre-norm layer with linear attention (Qwen3.5's Gated DeltaNet) in one call, for one sequence. */
interface MoquiMlDeltaLayer {
    readonly weight: null;
    readonly bias: null;
    /** `h (1, seq, hidden)` to the next hidden state, moving `state` on past the new positions. */
    forward(h: MoquiTensor, options?: { state?: MoquiMlDeltaState | null }): MoquiTensor;
}

/** What a `DeltaLayer` carries between calls: a fixed size, nothing until the first. It cannot be shortened. */
interface MoquiMlDeltaState {
    readonly bytes: number;
    reset(): void;
}

type MoquiMlDeltaLayerOptions = {
    k_heads: number;
    v_heads: number;
    head_dim: number;
    eps?: number;
    /** What the norms' weights are held less (1 for Qwen3.5's). */
    norm_offset?: number;
};

type MoquiMlConvOptions = {
    stride?: number | number[];
    padding?: number | number[] | "same" | "valid";
    dilation?: number | number[];
    groups?: number;
    output_padding?: number | number[];
};

interface MoquiMlModuleClass<O, M = MoquiMlModule> {
    new (weights: MoquiMlStateDict, prefix?: string, options?: O): M;
    (weights: MoquiMlStateDict, prefix?: string, options?: O): M;
}

interface MoquiMlNN {
    Linear: MoquiMlModuleClass<{}, MoquiMlLinear>;
    Conv1d: MoquiMlModuleClass<MoquiMlConvOptions>;
    Conv2d: MoquiMlModuleClass<MoquiMlConvOptions>;
    ConvTranspose1d: MoquiMlModuleClass<MoquiMlConvOptions>;
    /** `hold: 'file'`: a quantizing load's table at the file's dtype, its rows given at the load's. A quantized table (a GGUF's) stays quantized, its rows dequantized as looked up. */
    Embedding: MoquiMlModuleClass<{ hold?: "file" | "load" }>;
    LayerNorm: MoquiMlModuleClass<{ eps?: number }>;
    RMSNorm: MoquiMlModuleClass<{ eps?: number }>;
    GroupNorm: MoquiMlModuleClass<{ num_groups: number; eps?: number }>;
    BatchNorm1d: MoquiMlModuleClass<{ eps?: number }>;
    LSTM: MoquiMlModuleClass<{ num_layers?: number; batch_first?: boolean }, MoquiMlLSTM>;
    DecoderLayer: MoquiMlModuleClass<MoquiMlDecoderLayerOptions, MoquiMlDecoderLayer>;
    DeltaLayer: MoquiMlModuleClass<MoquiMlDeltaLayerOptions, MoquiMlDeltaLayer>;
}

/** `torch.nn.functional`'s names; keyword arguments in PyTorch's positional order or a trailing options object. */
interface MoquiMlFunctional {
    linear(x: MoquiTensor, weight: MoquiTensor, bias?: MoquiTensor | null): MoquiTensor;
    conv1d(x: MoquiTensor, weight: MoquiTensor, bias?: MoquiTensor | null, stride?: number | MoquiMlConvOptions, padding?: number | "same" | "valid", dilation?: number, groups?: number): MoquiTensor;
    conv2d(x: MoquiTensor, weight: MoquiTensor, bias?: MoquiTensor | null, stride?: number | number[] | MoquiMlConvOptions, padding?: number | number[] | "same" | "valid", dilation?: number | number[], groups?: number): MoquiTensor;
    conv_transpose1d(x: MoquiTensor, weight: MoquiTensor, bias?: MoquiTensor | null, stride?: number | MoquiMlConvOptions, padding?: number, output_padding?: number, groups?: number, dilation?: number): MoquiTensor;
    layer_norm(x: MoquiTensor, normalized_shape: number | number[], weight?: MoquiTensor | null, bias?: MoquiTensor | null, eps?: number): MoquiTensor;
    rms_norm(x: MoquiTensor, normalized_shape: number | number[], weight?: MoquiTensor | null, eps?: number): MoquiTensor;
    group_norm(x: MoquiTensor, num_groups: number, weight?: MoquiTensor | null, bias?: MoquiTensor | null, eps?: number): MoquiTensor;
    batch_norm(x: MoquiTensor, running_mean: MoquiTensor, running_var: MoquiTensor, weight?: MoquiTensor | null, bias?: MoquiTensor | null, training?: false, momentum?: number, eps?: number): MoquiTensor;
    embedding(input: MoquiTensor, weight: MoquiTensor): MoquiTensor;
    gelu(x: MoquiTensor, approximate?: "none" | "tanh" | { approximate?: "none" | "tanh" }): MoquiTensor;
    silu(x: MoquiTensor): MoquiTensor;
    /** `silu(gate) * up`, in one step on a GPU. */
    silu_mul(gate: MoquiTensor, up: MoquiTensor): MoquiTensor;
    relu(x: MoquiTensor): MoquiTensor;
    sigmoid(x: MoquiTensor): MoquiTensor;
    tanh(x: MoquiTensor): MoquiTensor;
    elu(x: MoquiTensor, alpha?: number): MoquiTensor;
    leaky_relu(x: MoquiTensor, negative_slope?: number): MoquiTensor;
    glu(x: MoquiTensor, dim?: number): MoquiTensor;
    softmax(x: MoquiTensor, dim?: number): MoquiTensor;
    log_softmax(x: MoquiTensor, dim?: number): MoquiTensor;
    normalize(x: MoquiTensor, p?: number | { p?: number; dim?: number; eps?: number }, dim?: number, eps?: number): MoquiTensor;
    /** The identity: inference only. */
    dropout(x: MoquiTensor, p?: number): MoquiTensor;
    pad(x: MoquiTensor, pad: number[], mode?: "constant" | "reflect" | "replicate" | "circular" | { mode?: string; value?: number }, value?: number): MoquiTensor;
    interpolate(x: MoquiTensor, options: { size?: number | number[]; scale_factor?: number | number[]; mode?: "nearest" | "linear" | "bilinear" | "trilinear"; align_corners?: boolean }): MoquiTensor;
    interpolate(x: MoquiTensor, size?: number | number[] | null, scale_factor?: number | number[] | null, mode?: string, align_corners?: boolean): MoquiTensor;
    /** Fused attention: `(b, h, s, d)` or `(h, s, d)`; grouped-query heads; a float or boolean mask; causal top left (`is_causal`) or bottom right (a step over a cache). */
    scaled_dot_product_attention(q: MoquiTensor, k: MoquiTensor, v: MoquiTensor, attn_mask?: MoquiTensor | null | { attn_mask?: MoquiTensor; is_causal?: boolean; causal?: "top_left" | "bottom_right" | number; scale?: number }, options?: { attn_mask?: MoquiTensor; is_causal?: boolean; causal?: "top_left" | "bottom_right" | number; scale?: number; half?: boolean; enable_gqa?: boolean } | number, is_causal?: boolean, scale?: number): MoquiTensor;
    /** Rotary embedding of `x (b, h, s, d)`; cos and sin per pair (`rope_cos_sin`) or Hugging Face's full width. Ours. */
    rope(x: MoquiTensor, cos: MoquiTensor, sin: MoquiTensor, options?: { style?: "half" | "interleaved"; layout?: "pairs" | "full" }): MoquiTensor;
    /** `[cos, sin]`, `(positions, rot / 2)`; positions a count (0 to n - 1) or a list. Ours. */
    rope_cos_sin(positions: number | MoquiMlNumberList, rot: number, options?: MoquiMlPlace & { theta?: number; offset?: number }): [MoquiTensor, MoquiTensor];
    /** A vocoder's SnakeBeta, `x + sin(x * a)^2 / (b + eps)` per channel (dim 1), `a`, `b` the exp of `alpha`, `beta` unless `logscale` is false. Ours. */
    snake_beta(x: MoquiTensor, alpha: MoquiTensor, beta: MoquiTensor, logscale?: boolean | { logscale?: boolean; eps?: number }, eps?: number): MoquiTensor;
}

type MoquiMlStftOptions = {
    n_fft: number;
    hop_length?: number;
    win_length?: number;
    window?: MoquiTensor;
    center?: boolean;
    pad_mode?: "reflect" | "constant" | "replicate";
    normalized?: boolean;
};

interface MoquiMlAudio {
    /** WAV or Ogg Opus as a float32 mono signal in [-1, 1) at `rate` (16000 by default), at most `max_seconds` (600). */
    decode(bytes: Uint8Array | ArrayBuffer, options?: { rate?: number; max_seconds?: number }): MoquiTensor;
    /** At 16-bit precision, through the call audio's resampler. */
    resample(x: MoquiTensor, from: number, to: number): MoquiTensor;
    mel_filterbank(options: { n_freqs: number; f_min?: number; f_max?: number; n_mels?: number; sample_rate?: number; norm?: "none" | "slaney"; mel_scale?: "htk" | "slaney" }): MoquiTensor;
    mel_spectrogram(x: MoquiTensor, options?: { sample_rate?: number; n_fft?: number; win_length?: number; hop_length?: number; f_min?: number; f_max?: number; n_mels?: number; power?: number; center?: boolean; pad_mode?: string; norm?: "none" | "slaney"; mel_scale?: "htk" | "slaney" }): MoquiTensor;
    /** Whisper's (and Qwen3-ASR's) log-mel features. Ours. */
    whisper_log_mel(x: MoquiTensor, options?: { sample_rate?: number; n_fft?: number; hop_length?: number; n_mels?: number }): MoquiTensor;
    /** No complex dtype: the real and imaginary parts. */
    stft(x: MoquiTensor, options: MoquiMlStftOptions): { real: MoquiTensor; imag: MoquiTensor };
    istft(real: MoquiTensor, imag: MoquiTensor, options: MoquiMlStftOptions & { length?: number }): MoquiTensor;
}

/** `ec.ml`: PyTorch's names on candle. docs/dev/JS-ML.md is the reference. */
interface MoquiMl {
    readonly F: MoquiMlFunctional;
    readonly nn: MoquiMlNN;
    readonly audio: MoquiMlAudio;
    readonly float32: "float32";
    readonly float: "float32";
    readonly float16: "float16";
    readonly half: "float16";
    readonly bfloat16: "bfloat16";
    readonly float64: "float64";
    readonly double: "float64";
    readonly int64: "int64";
    readonly long: "int64";
    readonly int32: "int32";
    readonly int: "int32";
    readonly int16: "int16";
    readonly uint8: "uint8";
    readonly uint32: "uint32";
    readonly bool: "uint8";
    /** From a typed array (one copy; `shape` reshapes it), nested arrays (float32 unless `dtype` says), a number or a tensor (copied). */
    tensor(data: MoquiMlData, options?: MoquiMlPlace & { shape?: number[] }): MoquiTensor;
    zeros(...dims: (number | MoquiMlPlace)[]): MoquiTensor;
    zeros(dims: MoquiMlDims, options?: MoquiMlPlace): MoquiTensor;
    ones(...dims: (number | MoquiMlPlace)[]): MoquiTensor;
    ones(dims: MoquiMlDims, options?: MoquiMlPlace): MoquiTensor;
    full(size: number | MoquiMlDims, fill_value: number, options?: MoquiMlPlace): MoquiTensor;
    zeros_like(x: MoquiTensor, options?: MoquiMlPlace): MoquiTensor;
    ones_like(x: MoquiTensor, options?: MoquiMlPlace): MoquiTensor;
    full_like(x: MoquiTensor, fill_value: number, options?: MoquiMlPlace): MoquiTensor;
    /** int64 when every bound is a whole number, float32 otherwise. */
    arange(end: number, options?: MoquiMlPlace): MoquiTensor;
    arange(start: number, end: number, step?: number, options?: MoquiMlPlace): MoquiTensor;
    linspace(start: number, end: number, steps: number, options?: MoquiMlPlace): MoquiTensor;
    /** Seeded by `manual_seed` or `{seed}`; not PyTorch's stream. */
    randn(...dims: (number | (MoquiMlPlace & { seed?: number }))[]): MoquiTensor;
    randn(dims: MoquiMlDims, options?: MoquiMlPlace & { seed?: number }): MoquiTensor;
    rand(...dims: (number | (MoquiMlPlace & { seed?: number }))[]): MoquiTensor;
    rand(dims: MoquiMlDims, options?: MoquiMlPlace & { seed?: number }): MoquiTensor;
    eye(n: number, m?: number | MoquiMlPlace, options?: MoquiMlPlace): MoquiTensor;
    cat(tensors: MoquiTensor[], dim?: number): MoquiTensor;
    stack(tensors: MoquiTensor[], dim?: number): MoquiTensor;
    where(condition: MoquiTensor, x: MoquiMlOperand, y: MoquiMlOperand): MoquiTensor;
    einsum(equation: string, ...operands: MoquiTensor[]): MoquiTensor;
    einsum(equation: string, operands: MoquiTensor[]): MoquiTensor;
    hann_window(n: number, options?: MoquiMlPlace & { periodic?: boolean }): MoquiTensor;
    manual_seed(seed: number): void;
    /** The devices this binary can compute on, the session's marked `default`, each of its `engine` (`candle`). */
    devices(): { name: string; kind: string; engine: string; default: boolean; [key: string]: unknown }[];
    // weights
    /** Safetensors (one, several, or `model.safetensors.index.json`) or one GGUF, under the model's directory; loaded once per process. */
    load(files: string | string[], options?: MoquiMlPlace & { verify?: boolean; quantize?: "q8_0" | "q4_k"; quantize_gpu?: "q8_0" | "q4_k"; only?: string }): MoquiMlStateDict;
    /** A state dict of tensors (tests, derived weights). */
    state_dict(tensors: Record<string, MoquiTensor>): MoquiMlStateDict;
    /** A shared library of the model scripts (`lib/transformer.js`): its value, run once per runtime. */
    require(name: string): any;
    // generating
    KVCache: {
        new (options?: { dim?: number; max_len?: number }): MoquiMlKVCache;
        new (dim?: number, max_len?: number): MoquiMlKVCache;
    };
    DeltaState: { new (): MoquiMlDeltaState };
    Sampler: { new (seed?: number): MoquiMlSampler };
    Grammar: {
        new (
            tokenizer: MoquiMlTokenizer,
            spec:
                | { schema: Record<string, unknown> | boolean }
                | { tools: (MoquiMlGrammarTool | { type?: string; function: MoquiMlGrammarTool })[]; name_key?: string; args_key?: string },
        ): MoquiMlGrammar;
    };
    sample(logits: MoquiTensor, options?: MoquiMlSampleOptions): number | number[];
    TinyAsr: { new (files: { recognizer: string; vad: string; detector?: string }): MoquiMlTinyAsr };
    VoiceDetector: { new (options: { file: string }): MoquiMlVoiceDetector };
    Phonon: {
        new (files: { config: string; weights: string; tokenizer: string; language?: string; quantize?: string }): MoquiMlPhonon;
    };
    PocketTts: {
        new (files: {
            weights: string;
            tokenizer: string;
            config: Record<string, unknown>;
            quantize?: string;
        }): MoquiMlPocketTts;
    };
    NemoChonk: {
        new (
            first: string,
            second: string | null,
            options?: {
                expert_quant?: "MXFP4" | "IQ1_M" | "Q3_K";
                mtp_drafts?: number;
                max_tokens?: number;
                contexts?: 1;
                prefill_chunk?: number;
                second_device?: string;
                parked_mb?: number;
                reserve_mb?: number;
            },
        ): MoquiMlNemoChonk;
    };
    Glimmer: {
        new (
            body: string,
            options?: {
                draft?: string;
                vision?: string;
                max_tokens?: number;
                contexts?: number;
                drafts?: number;
                prefill_chunk?: number;
                kv_cache?: string;
                second_device?: string;
                layer_split?: "primary" | "balanced";
                reserve_mb?: number;
            },
        ): MoquiMlGlimmer;
    };
    Qwen4: {
        new (
            body: string,
            engram: string | null,
            options?: {
                device?: string;
                second_device?: string;
                context?: number;
                contexts?: number;
                contexts_least?: number;
                kv_cache?: "auto" | "f32" | "f16" | "fp8";
                mtp?: boolean;
                prefill_chunk?: number;
                cpu_expert_layers?: number;
                engram_cache_mb?: number;
                reserve_mb?: number;
                reserve_others_mb?: number;
                decode_threads?: number;
                /** The vision tower's GGUF. */
                vision?: string;
                /** The text of the token that stands for an embedding, for a body whose file names none. */
                image_token?: string;
            },
        ): MoquiMlQwen4;
    };
    chat_template(template: string, messages: Record<string, unknown>[], options?: { tools?: unknown[]; add_generation_prompt?: boolean; [extra: string]: unknown }): string;
    // tokens
    tokenizer(source: string | MoquiMlStateDict): MoquiMlTokenizer;
    // files
    /** A UTF-8 text file of the model's directory (at most 16 MiB). */
    read_text(file: string): string;
    /** A JSON file of the model's directory (a checkpoint's `config.json`), parsed. */
    read_json(file: string): any;
    /**
     * An image a call came with (a PNG, JPEG, GIF or WebP file) as `(1, 3, height, width)` of -1 to 1: brought to at most
     * `max_area` pixels, never enlarged for it, and cut at its middle to sides that are whole multiples of `multiple`.
     */
    read_image(bytes: Uint8Array, options?: MoquiMlPlace & { max_area?: number; multiple?: number }): MoquiTensor;
    /** The same resampled to just this size, whatever its shape. */
    read_image(bytes: Uint8Array, options: MoquiMlPlace & { width: number; height: number }): MoquiTensor;
    /** Such an image's upright size in pixels, from its headers alone. */
    image_size(bytes: Uint8Array): { width: number; height: number };
    /** The SHA-256 of the parts, 64 hexadecimal digits: no two lists of parts have the same. */
    sha256(...parts: (string | Uint8Array)[]): string;
    // memory
    /** Runs `fn`; every tensor made meanwhile is freed when it returns, except those in its result (in arrays and plain objects). */
    scope<T>(fn: () => T): T;
    /** Takes the tensors in `value` out of every open scope. */
    keep<T>(value: T): T;
    /** Frees the tensors in `value` (a tensor, or arrays and plain objects of them) now. */
    dispose(value: unknown): void;
    /** The live tensor objects, the bytes they declare (a loaded weight and its views declare 0), the open scopes; with the engine's count of calls on (a measurement's, `moqui_ml::js::count_calls`), the `ec.ml` calls made and the milliseconds spent in them, else 0. */
    memory(): { tensors: number; bytes: number; scopes: number; calls: number; native_ms: number };
    /** Waits until the devices of the tensors in `value` (the session's device without any) have run the work queued on them, so that a time taken after it includes that work; nothing on the CPU. */
    synchronize(value?: unknown): void;
}
