// Copyright Amazon.com, Inc. or its affiliates. All Rights Reserved.
// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::uninlined_format_args)]

use std::ptr::NonNull;

use rquickjs::{Ctx, Error, FromJs, IntoJs, Result, Value};

use crate::buffer::Buffer;
use crate::utils::raw::Ref;

pub struct ArrayBufferView<'js> {
  value: Value<'js>,
  buffer: Option<RawArrayBuffer>,
}

struct RawArrayBuffer {
  len: usize,
  ptr: NonNull<u8>,
}

impl RawArrayBuffer {
  pub fn new(len: usize, ptr: NonNull<u8>) -> Self {
    Self { len, ptr }
  }
}

impl<'js> IntoJs<'js> for ArrayBufferView<'js> {
  fn into_js(self, _ctx: &Ctx<'js>) -> Result<Value<'js>> {
    Ok(self.value)
  }
}

impl<'js> FromJs<'js> for ArrayBufferView<'js> {
  fn from_js(_ctx: &Ctx<'js>, value: Value<'js>) -> Result<Self> {
    let ty_name = value.type_name();
    let memory = Ref::of(&value)
      .memory()
      .map(|memory| memory.start.map(|start| RawArrayBuffer::new(memory.length, start)));
    if let Some(buffer) = memory {
      return Ok(ArrayBufferView { value, buffer });
    }
    Err(Error::new_from_js(ty_name, "ArrayBufferView"))
  }
}

impl<'js> ArrayBufferView<'js> {
  pub fn from_buffer(ctx: &Ctx<'js>, buffer: Buffer) -> Result<Self> {
    let value = buffer.into_js(ctx)?;
    Self::from_js(ctx, value)
  }

  #[must_use]
  pub fn len(&self) -> usize {
    self.buffer.as_ref().map_or(0, |b| b.len)
  }

  #[allow(dead_code)]
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.len() == 0
  }

  #[must_use]
  pub fn as_bytes(&self) -> Option<&[u8]> {
    self
      .buffer
      .as_ref()
      .map(|b| unsafe { std::slice::from_raw_parts(b.ptr.as_ptr(), b.len) })
  }

  /// Mutable buffer for the view.
  ///
  /// # Safety
  /// This is only safe if you have a lock on the runtime.
  /// Do not pass it directly to other threads.
  pub fn as_bytes_mut(&mut self) -> Option<&mut [u8]> {
    self
      .buffer
      .as_ref()
      .map(|b| unsafe { std::slice::from_raw_parts_mut(b.ptr.as_ptr(), b.len) })
  }
}
