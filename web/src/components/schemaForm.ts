// Helpers to interpret the JSON Schema object returned by the
// plugin `config.schema` RPC into editable form fields (SPEC/M7 R2).

export type SchemaKind = 'string' | 'boolean' | 'integer' | 'paths' | 'unsupported';

export interface SchemaProp {
  key: string;
  title: string;
  titleJa?: string;
  description?: string;
  descriptionJa?: string;
  kind: SchemaKind;
  rawType: string;
  default?: unknown;
  hasDefault: boolean;
  required: boolean;
  nullable: boolean;
  minimum?: number;
  maximum?: number;
}

export interface ParsedSchema {
  title?: string;
  titleJa?: string;
  props: SchemaProp[];
  valid: boolean;
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function resolveTypeName(rawType: unknown): { name: string | null; nullable: boolean } {
  if (typeof rawType === 'string') {
    return { name: rawType, nullable: rawType === 'null' };
  }
  if (Array.isArray(rawType)) {
    const types = rawType.filter((t): t is string => typeof t === 'string');
    const nullable = types.includes('null');
    const name = types.find((t) => t !== 'null') ?? null;
    return { name, nullable };
  }
  return { name: null, nullable: false };
}

function firstItemType(items: unknown): string | null {
  if (!isPlainObject(items)) return null;
  const itemRaw = items['type'];
  if (typeof itemRaw === 'string') return itemRaw;
  if (Array.isArray(itemRaw)) {
    const item = itemRaw.find((t) => t !== 'null');
    return typeof item === 'string' ? item : null;
  }
  return null;
}

export function parseSchema(raw: unknown): ParsedSchema {
  if (!isPlainObject(raw)) {
    return { props: [], valid: false };
  }
  if (raw['type'] !== 'object' && (raw['type'] as unknown) !== undefined) {
    // Some plugins return the whole schema including a "type": null marker
    // on optional properties. Only the object root is acceptable.
    const rootType = raw['type'];
    if (typeof rootType === 'string' && rootType !== 'object') {
      return { props: [], valid: false };
    }
  }
  const properties = raw['properties'];
  if (!isPlainObject(properties)) {
    return { props: [], valid: false };
  }

  const requiredList = Array.isArray(raw['required'])
    ? (raw['required'] as unknown[]).filter((r): r is string => typeof r === 'string')
    : [];

  const props: SchemaProp[] = [];
  for (const [key, rawProp] of Object.entries(properties)) {
    if (!isPlainObject(rawProp)) continue;

    const { name, nullable } = resolveTypeName(rawProp['type']);

    // anyOf/oneOf with a single nullable type is also a supported marker.
    let effectiveName = name;
    let effectiveNullable = nullable;
    const combined = rawProp['anyOf'] ?? rawProp['oneOf'];
    if (effectiveName === null && Array.isArray(combined)) {
      let innerNullable = false;
      let innerName: string | null = null;
      for (const branch of combined) {
        if (!isPlainObject(branch)) continue;
        const resolved = resolveTypeName(branch['type']);
        if (resolved.name === 'null' || branch['const'] === null) {
          innerNullable = true;
        } else if (resolved.name) {
          innerName = resolved.name;
        }
      }
      if (innerName) {
        effectiveName = innerName;
        effectiveNullable = innerNullable;
      }
    }
    if (effectiveNullable && effectiveName === null) {
      effectiveName = 'null';
    }

    let kind: SchemaKind = 'unsupported';
    let rawType = effectiveName ?? 'unknown';
    if (effectiveName === 'string') {
      kind = 'string';
    } else if (effectiveName === 'boolean') {
      kind = 'boolean';
    } else if (effectiveName === 'integer' || effectiveName === 'number') {
      kind = 'integer';
    } else if (effectiveName === 'array') {
      const item = firstItemType(rawProp['items']);
      rawType = `array<${item ?? 'unknown'}>`;
      if (item === 'string') {
        kind = 'paths';
      }
    }

    const hasDefault = rawProp['default'] !== undefined;
    const minimum = rawProp['minimum'];
    const maximum = rawProp['maximum'];

    props.push({
      key,
      title:
        typeof rawProp['title'] === 'string' && rawProp['title'] !== ''
          ? (rawProp['title'] as string)
          : humanizeKey(key),
      titleJa:
        typeof rawProp['title_ja'] === 'string' && rawProp['title_ja'] !== ''
          ? (rawProp['title_ja'] as string)
          : undefined,
      description:
        typeof rawProp['description'] === 'string' ? (rawProp['description'] as string) : undefined,
      descriptionJa:
        typeof rawProp['description_ja'] === 'string'
          ? (rawProp['description_ja'] as string)
          : undefined,
      kind,
      rawType,
      default: hasDefault ? rawProp['default'] : undefined,
      hasDefault,
      required: requiredList.includes(key),
      nullable: effectiveNullable || effectiveName === 'null',
      minimum: typeof minimum === 'number' ? minimum : undefined,
      maximum: typeof maximum === 'number' ? maximum : undefined,
    });
  }

  return {
    title: typeof raw['title'] === 'string' ? (raw['title'] as string) : undefined,
    titleJa: typeof raw['title_ja'] === 'string' ? (raw['title_ja'] as string) : undefined,
    props,
    valid: true,
  };
}

export function localizedSchemaTitle(
  schema: ParsedSchema,
  locale: 'ja' | 'en'
): string | undefined {
  return locale === 'ja' ? schema.titleJa ?? schema.title : schema.title;
}

export function localizedSchemaPropTitle(
  prop: SchemaProp,
  locale: 'ja' | 'en'
): string {
  return locale === 'ja' ? prop.titleJa ?? prop.title : prop.title;
}

export function localizedSchemaPropDescription(
  prop: SchemaProp,
  locale: 'ja' | 'en'
): string | undefined {
  return locale === 'ja' ? prop.descriptionJa ?? prop.description : prop.description;
}

export function humanizeKey(key: string): string {
  return key
    .replace(/_/g, ' ')
    .replace(/\b\w/g, (c) => c.toUpperCase());
}

export function defaultString(prop: SchemaProp): string {
  if (prop.hasDefault && prop.default !== null && prop.default !== undefined) {
    return String(prop.default);
  }
  return '';
}

export function defaultInteger(prop: SchemaProp): string {
  if (prop.hasDefault && typeof prop.default === 'number') {
    return String(prop.default);
  }
  return '';
}

export function defaultBoolean(prop: SchemaProp): boolean {
  if (prop.hasDefault && typeof prop.default === 'boolean') {
    return prop.default;
  }
  return false;
}

export function defaultPaths(prop: SchemaProp): string[] {
  if (prop.hasDefault && Array.isArray(prop.default)) {
    return prop.default.map((v) => String(v));
  }
  return [];
}
