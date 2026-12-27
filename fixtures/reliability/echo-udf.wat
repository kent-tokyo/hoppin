;; hoppin-udf ABI 1: echo the request's rows as one appended output column.
;; A fresh instance per batch reuses this bounded input region.
(module
  (memory (export "memory") 1)
  (func (export "hoppin_udf_abi") (result i32) i32.const 1)
  (func (export "alloc") (param $length i32) (result i32)
    (local $pages i32)
    local.get $length i32.const 1024 i32.add i32.const 65535 i32.add
    i32.const 16 i32.shr_u local.set $pages
    local.get $pages memory.size i32.gt_u
    if
      local.get $pages memory.size i32.sub memory.grow
      i32.const -1 i32.eq if unreachable end
    end
    i32.const 1024)
  (func (export "run") (param $pointer i32) (param $length i32) (result i64)
    local.get $pointer i64.extend_i32_u i64.const 32 i64.shl
    local.get $length i64.extend_i32_u i64.or)
  (func (export "dealloc") (param i32 i32)))
