import { describe, expect, it } from 'vitest'
import Ajv2020 from 'ajv/dist/2020.js'
import addFormats from 'ajv-formats'
import schema from '../../schema/web-model-manifest.schema.json'
import webllm from '../../examples/web/manifest-webllm.json'
import transformers from '../../examples/web/manifest-transformers-js.json'
import onnx from '../../examples/web/manifest-onnx-runtime-web.json'
import { validateManifest } from './types.js'

describe('browser model JSON Schema', () => {
  it('accepts each canonical runtime fixture', () => {
    const ajv = new Ajv2020({ strict: false })
    addFormats(ajv)
    const validate = ajv.compile(schema)
    for (const fixture of [webllm, transformers, onnx]) {
      expect(validate(fixture), JSON.stringify(validate.errors)).toBe(true)
      expect(validateManifest(fixture as never)).toEqual([])
    }
  })

  it('rejects an artifact variant without an explicit runtime format', () => {
    const ajv = new Ajv2020({ strict: false })
    addFormats(ajv)
    const validate = ajv.compile(schema)
    expect(validate({ ...webllm, variants: [{ ...webllm.variants[0], runtime: undefined }] })).toBe(false)
  })
})
