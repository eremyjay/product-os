import { describe, expect, it } from 'vitest'
import { selectVariant, validateManifest, type ModelManifest } from './types.js'

const manifest: ModelManifest = {
  schema_version: 1, id: 'test', name: 'Test model', task: 'chat', variants: [{
    id: 'test-webllm', runtime: 'webllm', format: 'mlc', assets: [{ location: 'https://example.test/model', role: 'weights' }], requirements: { webgpu: true, execution_providers: ['webgpu'] },
  }],
}

describe('browser model manifest', () => {
  it('accepts a valid runtime-specific variant', () => { expect(validateManifest(manifest)).toEqual([]) })
  it('rejects missing variants and malformed sha256 values', () => {
    const invalid = structuredClone(manifest)
    invalid.variants[0].assets[0].integrity = { algorithm: 'sha256', value: 'bad' }
    invalid.variants[0].assets[0].location = ''
    expect(validateManifest(invalid)).toContain('variants[0].assets[0].integrity.value must be a 64-character sha256 digest')
    expect(validateManifest(invalid)).toContain('variants[0].assets[0].location must not be empty')
    expect(validateManifest({ ...manifest, variants: [] })).toContain('variants must contain at least one runtime variant')
  })
  it('preserves custom runtime ids as extensible values', () => {
    const custom = { ...manifest, variants: [{ ...manifest.variants[0], runtime: 'future-runtime' }] }
    expect(validateManifest(custom)).toEqual([])
  })
  it('rejects credential-bearing or traversing asset locations', () => {
    const unsafe = structuredClone(manifest)
    unsafe.variants[0].assets[0].location = 'https://user:pass@example.test/model?TOKEN=secret'
    expect(validateManifest(unsafe)).toContain('variants[0].assets[0].location must be an http(s) URL or a safe package-relative path without credentials or parent-directory segments')
    unsafe.variants[0].assets[0].location = '../outside/model.onnx'
    expect(validateManifest(unsafe)).toContain('variants[0].assets[0].location must be an http(s) URL or a safe package-relative path without credentials or parent-directory segments')
  })
  it('selects only variants with compatible declared providers', () => {
    expect(selectVariant(manifest, 'webllm', ['webgpu'])).toBe(manifest.variants[0])
    expect(selectVariant(manifest, 'webllm', ['wasm'])).toBeUndefined()
    expect(selectVariant(manifest, 'future-runtime', ['webgpu'])).toBeUndefined()
  })
})
