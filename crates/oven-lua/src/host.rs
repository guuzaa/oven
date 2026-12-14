//! The VM keeps only the current call's reply channel, never app or turn handles.
use crate::worker::Bridge;
use mlua::{Error, Lua, LuaSerdeExt, Result, Table, Value};
use oven_plugin::{Manifest, Request};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Default)]
pub(crate) struct HostBridge(Rc<RefCell<Option<Bridge>>>);

impl HostBridge {
    pub fn bind(&self, bridge: Option<Bridge>) {
        self.0.replace(bridge);
    }

    async fn send(&self, request: Request) -> Result<serde_json::Value> {
        let bridge = self
            .0
            .borrow()
            .clone()
            .ok_or_else(|| Error::runtime("host API requires a callback"))?;
        let (reply, result) = tokio::sync::oneshot::channel();
        bridge
            .send((request, reply))
            .await
            .map_err(|_| Error::runtime("host stopped"))?;
        result
            .await
            .map_err(|_| Error::runtime("host stopped"))?
            .map_err(Error::runtime)
    }

    pub fn install(lua: &Lua, oven: &Table, manifest: &Manifest) -> Result<Self> {
        let bridge = Self::default();
        let caps = &manifest.capabilities;
        if caps.contains("kv") {
            let kv = lua.create_table()?;
            let host = bridge.clone();
            kv.set(
                "get",
                lua.create_async_function(move |lua, key: String| {
                    let host = host.clone();
                    async move {
                        let result = host.send(Request::Get(key)).await?;
                        match result.get("value") {
                            Some(v) => lua.to_value(v),
                            None => Ok(Value::Nil),
                        }
                    }
                })?,
            )?;
            let host = bridge.clone();
            kv.set(
                "set",
                lua.create_async_function(move |lua, (key, value): (String, Value)| {
                    let host = host.clone();
                    async move {
                        if value.is_nil() {
                            return Err(Error::runtime("use kv.delete or oven.null"));
                        }
                        host.send(Request::Set(key, lua.from_value(value)?)).await?;
                        Ok(())
                    }
                })?,
            )?;
            let host = bridge.clone();
            kv.set(
                "delete",
                lua.create_async_function(move |_, key: String| {
                    let host = host.clone();
                    async move {
                        host.send(Request::Delete(key)).await?;
                        Ok(())
                    }
                })?,
            )?;
            oven.set("kv", kv)?;
        }
        if caps.contains("status") {
            let host = bridge.clone();
            oven.set(
                "status",
                lua.create_async_function(move |_, text: Option<String>| {
                    let host = host.clone();
                    async move {
                        host.send(Request::Status(text)).await?;
                        Ok(())
                    }
                })?,
            )?;
        }
        if caps.contains("emit") {
            let host = bridge.clone();
            oven.set(
                "emit",
                lua.create_async_function(move |lua, (name, data): (String, Value)| {
                    let host = host.clone();
                    async move {
                        host.send(Request::Emit(name, lua.from_value(data)?))
                            .await?;
                        Ok(())
                    }
                })?,
            )?;
        }
        if caps.contains("call_tool") {
            let host = bridge.clone();
            oven.set(
                "call_tool",
                lua.create_async_function(move |lua, (name, args): (String, Table)| {
                    let host = host.clone();
                    async move {
                        let data = host
                            .send(Request::Tool(name, lua.from_value(Value::Table(args))?))
                            .await?;
                        lua.to_value(&data)
                    }
                })?,
            )?;
        }
        Ok(bridge)
    }
}
