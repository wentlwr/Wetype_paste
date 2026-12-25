//! Offline responses for the SDK's test-only Session and COS transports.
use crate::{Client, ClientOptions, Error, Result};
use prost::Message;
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};
use wx_ime_protocol::{clipboard::CosUrl, transport, wire};

#[derive(Clone, Default)]
pub(crate) struct TestServer {
    replies: Arc<Mutex<VecDeque<(u32, Vec<u8>)>>>,
    objects: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

impl TestServer {
    fn reply(&self, command: u32, message: impl Message) {
        self.replies
            .lock()
            .unwrap()
            .push_back((command, message.encode_to_vec()));
    }

    pub(crate) fn api<R: Message + Default>(&self, command: u32, _: impl Message) -> Result<R> {
        let (expected, bytes) = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected API call");
        assert_eq!(command, expected);
        Ok(R::decode(bytes.as_slice()).expect("invalid test reply"))
    }

    pub(crate) fn put(&self, url: &CosUrl, bytes: Vec<u8>) -> Result<()> {
        self.objects
            .lock()
            .unwrap()
            .insert(url.expose().into(), bytes);
        Ok(())
    }

    pub(crate) fn get(&self, url: &CosUrl, limit: usize) -> Result<Vec<u8>> {
        let objects = self.objects.lock().unwrap();
        let bytes = objects.get(url.expose()).ok_or(Error::CosHttp(404))?;
        if bytes.len() > limit {
            return Err(Error::Invalid("COS download exceeds limit"));
        }
        Ok(bytes.clone())
    }
}

fn group(version: u64) -> wire::GroupResponse {
    wire::GroupResponse {
        status: Some(0),
        group: Some(wire::Group {
            group_id: Some(7),
            devices: [1, 2]
                .map(|uin| wire::BoundInfo {
                    uin: Some(uin),
                    device: None,
                })
                .into(),
            clipboard: Some(wire::ClipboardMsg {
                version: Some(version),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[tokio::test]
async fn image_upload_is_not_published_over_a_newer_copy() {
    let dir = tempfile::tempdir().unwrap();
    let mut client = Client::open_local(ClientOptions::new(dir.path(), "local")).unwrap();
    let server = TestServer::default();
    let inner = Arc::get_mut(&mut client.inner).unwrap();
    let session = inner.session.get_mut();
    session.store.state.uin = 1;
    session.test_server = Some(server.clone());
    inner.cos.test_server = Some(server.clone());

    let url = "https://test.myqcloud.com/object";
    server.reply(transport::GROUP, group(4));
    server.reply(
        transport::COS_CREDENTIALS,
        wire::CosResponse {
            upload_url: Some(url.into()),
            download_url: Some(url.into()),
            size_limit_kib: Some(1),
            ..Default::default()
        },
    );
    server.reply(transport::GROUP, group(5));
    // No SEND_CLIPBOARD reply. Publishing after the second check must fail the test.
    let mut seen = Vec::new();
    let result = client
        .send_image_to_group_if(b"image", 7, |version| {
            seen.push(version);
            version == 4
        })
        .await;
    assert!(matches!(result, Err(Error::Canceled)));
    assert_eq!(seen, [4, 5]);
    assert!(server.replies.lock().unwrap().is_empty());
    let uploaded = client
        .inner
        .cos
        .get(&CosUrl::parse(url).unwrap(), 1024)
        .await
        .unwrap();
    assert!(!uploaded.is_empty());
}
